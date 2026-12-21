//! Everything VoxForge does, apart from drawing it. The window only shows `State` and calls the methods here;
//! so do the hotkeys and the notification-area menu, which must work while the window is hidden.
//!
//! Slow work runs on plain threads (`run`), which may stop and wait for the user with `ask`.
//! Lock order: `engine` before `state`; neither is held while waiting for anything else.

use crate::audio::devices::{self, Device};
use crate::audio::effects::EffectBank;
use crate::audio::engine::{Engine, EngineEvent, Live, Preview};
use crate::audio::soundboard::{Clip, PlayState, Soundboard};
use crate::audio::voices::VOICES;
use crate::boards::{self, Board};
use crate::hotkey::{Hotkey, ALT, CTRL};
use crate::links::{self, LinkError};
use crate::net::{self, Cancel};
use crate::settings::{Settings, PROFILE};
use crate::shell::{self, InstanceLock, Shell, ShellEvent, TrayState};
use crate::sources::{self, RemoteBoard, RemoteSound, Request, Site, SITES};
use crate::updater::{self, Update, Version};
use crate::{cable, window};
use eframe::egui;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Actions a hotkey can trigger: target id and label.
pub const ACTIONS: [(&str, &str); 7] = [
    ("action:toggleEffects", "Activer / couper les effets"),
    ("action:toggleMute", "Couper / rétablir le micro"),
    ("action:stopSounds", "Arrêter tous les sons"),
    ("action:pauseSounds", "Pause / reprendre les sons"),
    ("action:nextVoice", "Voix suivante"),
    ("action:previousVoice", "Voix précédente"),
    ("action:toggleEngine", "Démarrer / arrêter VoxForge"),
];

/// Sounds are decoded at this rate until an engine tells better.
const USUAL_RATE: u32 = 48000;

#[derive(Clone, Copy, PartialEq)]
pub enum Mood {
    Neutral,
    Good,
    Warning,
}

pub struct Status {
    pub text: String,
    pub mood: Mood,
    pub since: Instant,
}

pub struct Download {
    pub text: String,
    pub progress: f32,
    cancel: Cancel,
}

#[derive(Clone)]
pub enum DialogKind {
    Text { value: String, hint: &'static str, ok: &'static str },
    /// The last button is the main one.
    Buttons(Vec<&'static str>),
    Hotkey,
}

#[derive(Clone)]
pub struct Dialog {
    pub id: u64,
    pub title: String,
    pub message: String,
    pub kind: DialogKind,
    answer: Sender<Answer>,
}

pub enum Answer {
    Cancelled,
    Text(String),
    Button(usize),
    Hotkey(Hotkey),
    ClearHotkey,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Adding {
    No,
    Running,
    Done,
    Failed,
}

#[derive(Clone)]
pub struct RemoteItem {
    pub sound: Arc<RemoteSound>,
    pub adding: Adding,
}

/// What the Sources page lists.
#[derive(Clone)]
pub struct Listing {
    pub request: Option<Request>,
    pub title: String,
    pub hint: String,
    pub sounds: Vec<RemoteItem>,
    pub boards: Vec<RemoteBoard>,
    pub has_more: bool,
    /// Shown in the middle when there is nothing to list.
    pub empty: Option<String>,
    page: usize,
}

pub struct Sources {
    pub site: Site,
    pub listing: Listing,
    /// The results to come back to from a soundboard, and how far they were scrolled.
    pub before_board: Option<Box<(Listing, f32)>>,
    pub loading: bool,
    /// Sound being listened to.
    pub previewing: Option<String>,
    /// Progress of "add all": done, total.
    pub adding_all: Option<(usize, usize)>,
    /// Where the list must scroll to, once.
    pub scroll_to: Option<f32>,
    cancel: Cancel,
}

pub struct State {
    pub settings: Settings,
    pub status: Status,
    /// Sample rate of the running engine.
    pub running: Option<u32>,
    /// Position in `VOICES`.
    pub voice: Option<usize>,
    /// The voice was chosen from outside the page: it has to be brought into view.
    pub show_voice: bool,
    pub boards: Vec<Board>,
    pub board: u64,
    pub target_board: Option<u64>,
    pub inputs: Vec<Device>,
    pub outputs: Vec<Device>,
    default_input: Option<String>,
    default_output: Option<String>,
    pub dialogs: Vec<Dialog>,
    pub download: Option<Download>,
    pub installing_tool: bool,
    /// Text of the cable button while the installer is being fetched.
    pub cable_work: Option<String>,
    pub sources: Sources,
    pub checking_update: bool,
    pub update_text: String,
    /// A checked update, ready to be put in place, and its folder.
    pub ready_update: Option<(Update, PathBuf)>,
    refused_hotkeys: HashSet<String>,
    capturing_hotkey: bool,
}

impl State {
    pub fn current_board(&self) -> Option<&Board> {
        self.boards.iter().find(|b| b.id == self.board)
    }

    /// The board new sounds from the web go to.
    pub fn target(&self) -> Option<&Board> {
        let mine = || self.boards.iter().filter(|b| !b.is_built_in());
        mine()
            .find(|b| Some(b.id) == self.target_board)
            .or_else(|| mine().find(|b| b.id == self.board))
            .or_else(|| mine().next())
    }

    pub fn mic(&self) -> Option<&Device> {
        pick(&self.inputs, [&self.settings.mic_id, &self.default_input])
    }

    pub fn monitor(&self) -> Option<&Device> {
        pick(&self.outputs, [&self.settings.monitor_id, &self.default_output])
    }

    /// Where the voice goes: the user's choice (which can be "none"), else the virtual cable.
    pub fn output(&self) -> Option<&Device> {
        let chosen = self.settings.output_id.as_deref();
        if chosen == Some("") {
            return None;
        }
        self.outputs.iter().find(|d| Some(d.id.as_str()) == chosen).or_else(|| self.cable())
    }

    pub fn cable(&self) -> Option<&Device> {
        self.outputs.iter().find(|d| d.is_virtual_cable())
    }

    /// Hotkey of a target as shown in the window; empty when it has none.
    pub fn hotkey_text(&self, target: &str) -> String {
        let hotkey = self.settings.hotkeys.as_ref().and_then(|h| Hotkey::parse(h.get(target)?));
        let warning = if self.refused_hotkeys.contains(target) { " ⚠" } else { "" };
        hotkey.map_or(String::new(), |h| format!("{h}{warning}"))
    }

    fn set_status(&mut self, text: impl Into<String>, mood: Mood) {
        self.status = Status { text: text.into(), mood, since: Instant::now() };
    }

    fn remote(&mut self, url: &str, adding: Adding) {
        let before = self.sources.before_board.as_mut().map(|b| &mut b.0);
        for listing in [Some(&mut self.sources.listing), before].into_iter().flatten() {
            listing.sounds.iter_mut().filter(|i| i.sound.url == url).for_each(|i| i.adding = adding);
        }
    }

    fn live_mood(&self) -> Mood {
        if self.running.is_some() {
            Mood::Good
        } else {
            Mood::Neutral
        }
    }
}

fn pick<'a>(devices: &'a [Device], wanted: [&Option<String>; 2]) -> Option<&'a Device> {
    wanted.into_iter().flatten().find_map(|id| devices.iter().find(|d| d.id == *id)).or(devices.first())
}

pub fn voice_target(voice: usize) -> String {
    format!("voice:{}", VOICES[voice].name)
}

/// Files are named relative to the boards folder, as "board\file.mp3".
pub fn pad_target(clip: &Clip) -> String {
    match clip.path() {
        None => format!("pad:builtin/{}", clip.name),
        Some(path) => format!("pad:{}", path.strip_prefix(&*boards::ROOT).unwrap_or(path).display()),
    }
}

fn default_hotkeys() -> BTreeMap<String, String> {
    [("toggleEffects", "E"), ("toggleMute", "M"), ("stopSounds", "S"), ("pauseSounds", "P"), ("nextVoice", "Right"), ("previousVoice", "Left")]
        .iter()
        .map(|(action, key)| (format!("action:{action}"), format!("{}:{key}", CTRL | ALT)))
        .collect()
}

fn plural(count: usize) -> &'static str {
    if count > 1 {
        "s"
    } else {
        ""
    }
}

pub struct Core {
    pub bank: Arc<EffectBank>,
    pub sounds: Arc<Soundboard>,
    pub live: Arc<Live>,
    ctx: egui::Context,
    window: window::Window,
    state: Mutex<State>,
    engine: Mutex<Option<Engine>>,
    /// Counts engines, so a late failure of an old one does not stop its successor.
    engine_number: AtomicU64,
    preview: Mutex<Option<Preview>>,
    shell: OnceLock<Shell>,
    hotkey_turn: Mutex<()>,
    quitting: AtomicBool,
    instance: InstanceLock,
}

impl Core {
    pub fn start(ctx: egui::Context, window: window::Window, instance: InstanceLock) -> Arc<Self> {
        let mut settings = Settings::load();
        settings.hotkeys.get_or_insert_with(default_hotkeys);
        let (bank, live, sounds) = (Arc::new(EffectBank::new()), Arc::new(Live::new()), Arc::new(Soundboard::new()));
        live.set_input_gain(settings.input_gain as f32);
        sounds.set_volume(settings.soundboard_volume as f32);
        let voice = VOICES.iter().position(|v| Some(v.name) == settings.preset.as_deref());
        if !settings.restore_effects(&bank) {
            if let Some(voice) = voice {
                VOICES[voice].apply_to(&bank);
            }
        }
        let mut state = State {
            status: Status { text: "À l'arrêt".into(), mood: Mood::Neutral, since: Instant::now() },
            running: None,
            voice,
            show_voice: false,
            boards: Vec::new(),
            board: 0,
            target_board: None,
            inputs: Vec::new(),
            outputs: Vec::new(),
            default_input: None,
            default_output: None,
            dialogs: Vec::new(),
            download: None,
            installing_tool: false,
            cable_work: None,
            sources: Sources {
                site: SITES[0].site,
                listing: Listing {
                    request: None,
                    title: String::new(),
                    hint: String::new(),
                    sounds: Vec::new(),
                    boards: Vec::new(),
                    has_more: false,
                    empty: None,
                    page: 1,
                },
                before_board: None,
                loading: false,
                previewing: None,
                adding_all: None,
                scroll_to: None,
                cancel: Cancel::default(),
            },
            checking_update: false,
            update_text: format!("Version installée : v{}", Version::current()),
            ready_update: None,
            refused_hotkeys: HashSet::new(),
            capturing_hotkey: false,
            settings,
        };
        load_boards(&mut state);

        let core = Arc::new(Self {
            bank,
            sounds,
            live,
            ctx,
            window,
            state: Mutex::new(state),
            engine: Mutex::new(None),
            engine_number: AtomicU64::new(0),
            preview: Mutex::new(None),
            shell: OnceLock::new(),
            hotkey_turn: Mutex::new(()),
            quitting: AtomicBool::new(false),
            instance,
        });
        // Audio devices are never touched from the window's thread, which Windows needs set up differently.
        core.run(|c| c.read_devices());
        core.run(|c| {
            let events = c.clone();
            if let Some(shell) = Shell::start(move |event| events.on_shell_event(event)) {
                let _ = c.shell.set(shell);
            }
            c.refresh_tray();
            c.apply_hotkeys();
        });
        let shown = core.clone();
        core.instance.on_show_request(move || shown.show_window());
        core.run(|c| c.look_for_updates());
        std::thread::spawn(updater::clean_up);
        core
    }

    /// Runs slow work away from the window's thread.
    pub fn run(self: &Arc<Self>, task: impl FnOnce(&Arc<Self>) + Send + 'static) {
        let core = self.clone();
        std::thread::spawn(move || task(&core));
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn redraw(&self) {
        self.ctx.request_repaint();
    }

    pub fn set_status(&self, text: impl Into<String>, mood: Mood) {
        self.state().set_status(text, mood);
        self.redraw();
    }

    fn warn(&self, text: impl Into<String>) {
        self.set_status(text, Mood::Warning);
    }

    fn rate(&self) -> u32 {
        self.state().running.unwrap_or(USUAL_RATE)
    }

    // ---------------------------------------------------------------- questions to the user

    /// Shows a dialog and waits for the answer. Never call it from the window's thread.
    fn ask(&self, title: &str, message: impl Into<String>, kind: DialogKind) -> Answer {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let (answer, wait) = channel();
        let id = NEXT.fetch_add(1, Relaxed);
        self.state().dialogs.push(Dialog { id, title: title.into(), message: message.into(), kind, answer });
        self.redraw();
        wait.recv().unwrap_or(Answer::Cancelled)
    }

    /// True when the user chose the second, main button.
    fn confirm(&self, title: &str, message: impl Into<String>, no: &'static str, yes: &'static str) -> bool {
        matches!(self.ask(title, message, DialogKind::Buttons(vec![no, yes])), Answer::Button(1))
    }

    fn ask_text(&self, title: &str, message: &str, value: &str) -> Option<String> {
        match self.ask(title, message, DialogKind::Text { value: value.into(), hint: "", ok: "OK" }) {
            Answer::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn answer(&self, dialog: u64, answer: Answer) {
        let mut state = self.state();
        if let Some(at) = state.dialogs.iter().position(|d| d.id == dialog) {
            let _ = state.dialogs.remove(at).answer.send(answer);
        }
        drop(state);
        self.redraw();
    }

    // ---------------------------------------------------------------- window, notification area, quitting

    /// False while nobody can see the window, which then needs no drawing.
    pub fn is_shown(&self) -> bool {
        self.window.is_shown()
    }

    pub fn show_window(&self) {
        self.window.show();
        self.redraw();
    }

    /// The user closed the window: hide it or quit, as they chose.
    pub fn close_window(self: &Arc<Self>) {
        let (to_tray, first_time) = {
            let mut state = self.state();
            let to_tray = state.settings.close_to_tray && self.shell.get().is_some();
            (to_tray, to_tray && !std::mem::replace(&mut state.settings.tray_hint_shown, true))
        };
        if !to_tray {
            return self.quit(None);
        }
        self.window.hide();
        self.stop_preview();
        if first_time {
            self.notify(
                "VoxForge reste actif",
                "Ta voix continue. Retrouve VoxForge dans la flèche en bas à droite ; clic droit sur l'icône pour quitter.",
            );
        }
        self.run(|c| c.save());
    }

    fn notify(&self, title: &str, message: &str) {
        if let Some(shell) = self.shell.get() {
            shell.notify(title, message);
        }
    }

    /// Tells the notification-area icon what is going on.
    fn refresh_tray(&self) {
        let running = self.state().running.is_some();
        if let Some(shell) = self.shell.get() {
            shell.set_state(TrayState { running, effects: self.bank.enabled(), muted: self.live.muted() });
        }
        self.redraw();
    }

    fn on_shell_event(self: &Arc<Self>, event: ShellEvent) {
        match event {
            ShellEvent::Hotkey(target) => self.trigger(&target),
            ShellEvent::Open => self.show_window(),
            ShellEvent::ToggleEngine => self.toggle_engine(),
            ShellEvent::ToggleEffects => self.toggle_effects(),
            ShellEvent::ToggleMute => self.toggle_mute(),
            ShellEvent::Quit => self.quit(None),
            ShellEvent::SessionEnding => self.save(),
        }
    }

    pub fn save(&self) {
        let settings = {
            let mut state = self.state();
            state.settings.capture_effects(&self.bank);
            state.settings.input_gain = self.live.input_gain() as f64;
            state.settings.soundboard_volume = self.sounds.volume() as f64;
            state.settings.clone()
        };
        settings.save();
    }

    /// Ends the app, putting a downloaded update in place on the way out. `restart` is a program to start afterwards.
    fn quit(self: &Arc<Self>, restart: Option<PathBuf>) {
        if self.quitting.swap(true, Relaxed) {
            return;
        }
        self.window.hide();
        self.run(move |c| {
            c.save();
            c.stop_preview();
            c.halt(&mut c.engine.lock().unwrap_or_else(|e| e.into_inner()));
            if let Some(shell) = c.shell.get() {
                shell.remove_icon();
            }
            let staged = c.state().ready_update.take();
            if let Some((_, folder)) = staged.filter(|_| restart.is_none()) {
                // On failure the update is simply found again at the next start.
                let _ = updater::install(&folder);
            }
            if let Some(exe) = restart {
                c.instance.release();
                let _ = std::process::Command::new(exe).spawn();
            }
            std::process::exit(0);
        });
    }

    // ---------------------------------------------------------------- hotkeys

    fn trigger(self: &Arc<Self>, target: &str) {
        match target {
            "action:toggleEffects" => self.toggle_effects(),
            "action:toggleMute" => self.toggle_mute(),
            "action:stopSounds" => self.sounds.stop_all(),
            "action:pauseSounds" => self.toggle_pause_sounds(),
            "action:nextVoice" => self.step_voice(1),
            "action:previousVoice" => self.step_voice(VOICES.len() - 1),
            "action:toggleEngine" => self.toggle_engine(),
            _ => {
                if let Some(voice) = (0..VOICES.len()).find(|v| voice_target(*v) == target) {
                    return self.announce_voice(voice);
                }
                let clip = self.state().boards.iter().flat_map(|b| &b.clips).find(|c| pad_target(c) == target).cloned();
                if let Some(clip) = clip {
                    self.play(clip);
                }
            }
        }
        self.redraw();
    }

    /// Registers every hotkey with Windows again.
    fn apply_hotkeys(&self) {
        let Some(shell) = self.shell.get() else { return };
        let _turn = self.hotkey_turn.lock();
        let wanted: Vec<(String, Hotkey)> = {
            let state = self.state();
            let mut known: HashSet<String> = ACTIONS.iter().map(|a| a.0.to_string()).collect();
            known.extend((0..VOICES.len()).map(voice_target));
            known.extend(state.boards.iter().flat_map(|b| &b.clips).map(|c| pad_target(c)));
            let saved = state.settings.hotkeys.iter().flatten();
            // None at all while a new one is being chosen, so the keys reach the dialog.
            saved
                .filter(|(target, _)| !state.capturing_hotkey && known.contains(*target))
                .filter_map(|(target, hotkey)| Some((target.clone(), Hotkey::parse(hotkey)?)))
                .collect()
        };
        let refused = shell.set_hotkeys(wanted.clone());
        let mut state = self.state();
        if !refused.is_empty() {
            let names: Vec<String> =
                wanted.iter().filter(|(target, _)| refused.contains(target)).map(|(_, h)| h.to_string()).collect();
            state.set_status(format!("Raccourci(s) déjà pris par une autre app : {}", names.join(", ")), Mood::Warning);
        }
        state.refused_hotkeys = refused.into_iter().collect();
        drop(state);
        self.redraw();
    }

    pub fn edit_hotkey(self: &Arc<Self>, target: String, label: String) {
        self.run(move |c| {
            c.state().capturing_hotkey = true;
            c.apply_hotkeys();
            let answer = c.ask("Raccourci clavier", format!("Pour « {label} »"), DialogKind::Hotkey);
            {
                let mut state = c.state();
                state.capturing_hotkey = false;
                let hotkeys = state.settings.hotkeys.get_or_insert_default();
                match answer {
                    Answer::Hotkey(hotkey) => {
                        if let Some(text) = hotkey.serialize() {
                            // One combination does one thing: the newest wins.
                            hotkeys.retain(|_, other| *other != text);
                            hotkeys.insert(target, text);
                        }
                    }
                    Answer::ClearHotkey => {
                        hotkeys.remove(&target);
                    }
                    _ => {}
                }
            }
            c.apply_hotkeys();
            c.save();
        });
    }

    pub fn clear_hotkey(self: &Arc<Self>, target: &str) {
        self.state().settings.hotkeys.get_or_insert_default().remove(target);
        self.run(|c| {
            c.apply_hotkeys();
            c.save();
        });
    }

    // ---------------------------------------------------------------- voices

    pub fn select_voice(&self, voice: usize) {
        VOICES[voice].apply_to(&self.bank);
        {
            let mut state = self.state();
            state.voice = Some(voice);
            state.settings.preset = Some(VOICES[voice].name.into());
        }
        self.refresh_tray();
    }

    fn announce_voice(&self, voice: usize) {
        self.select_voice(voice);
        let mut state = self.state();
        state.show_voice = true;
        let mood = state.live_mood();
        state.set_status(format!("Voix : {}", VOICES[voice].name), mood);
    }

    fn step_voice(&self, steps: usize) {
        let current = self.state().voice;
        self.announce_voice(current.map_or(if steps == 1 { 0 } else { VOICES.len() - 1 }, |v| (v + steps) % VOICES.len()));
    }

    /// Back to the natural voice.
    pub fn clear_effects(&self) {
        self.bank.all.iter().for_each(|e| e.set_enabled(false));
        let mut state = self.state();
        state.voice = None;
        state.settings.preset = None;
    }

    pub fn toggle_effects(&self) {
        let on = !self.bank.enabled();
        self.bank.set_enabled(on);
        let mood = self.state().live_mood();
        self.set_status(if on { "Effets activés" } else { "Effets coupés : voix naturelle" }, mood);
        self.refresh_tray();
    }

    pub fn toggle_mute(&self) {
        let muted = !self.live.muted();
        self.live.set_muted(muted);
        if muted {
            self.warn("Micro coupé");
        } else {
            self.set_status("Micro rétabli", Mood::Good);
        }
        self.refresh_tray();
    }

    // ---------------------------------------------------------------- devices and engine

    fn read_devices(&self) {
        let (inputs, outputs) = (devices::inputs(), devices::outputs());
        let defaults = (devices::default_input(), devices::default_output());
        let mut state = self.state();
        (state.inputs, state.outputs) = (inputs, outputs);
        (state.default_input, state.default_output) = defaults;
        drop(state);
        self.redraw();
    }

    pub fn refresh_devices(self: &Arc<Self>) {
        self.run(|c| {
            c.read_devices();
            if c.state().running.is_some() {
                c.start_engine();
            }
        });
    }

    /// Changes a device choice, and moves the running voice to it.
    pub fn change_devices(self: &Arc<Self>, change: impl FnOnce(&mut Settings)) {
        let running = {
            let mut state = self.state();
            change(&mut state.settings);
            state.running.is_some()
        };
        if running {
            self.run(|c| c.start_engine());
        }
    }

    pub fn toggle_engine(self: &Arc<Self>) {
        self.run(|c| {
            if c.state().running.is_none() {
                return c.start_engine();
            }
            c.halt(&mut c.engine.lock().unwrap_or_else(|e| e.into_inner()));
            c.set_status("À l'arrêt", Mood::Neutral);
            c.refresh_tray();
        });
    }

    fn halt(&self, engine: &mut Option<Engine>) {
        self.engine_number.fetch_add(1, Relaxed);
        *engine = None;
        self.sounds.stop_all();
        self.state().running = None;
    }

    fn start_engine(self: &Arc<Self>) {
        // On a fresh start the list of devices may still be on its way.
        if self.state().inputs.is_empty() {
            self.read_devices();
        }
        let mut slot = self.engine.lock().unwrap_or_else(|e| e.into_inner());
        let (mic, outputs) = {
            let state = self.state();
            let monitor = state.monitor().filter(|_| state.settings.monitor_enabled);
            let mut outputs: Vec<String> = state.output().into_iter().chain(monitor).map(|d| d.id.clone()).collect();
            outputs.dedup();
            (state.mic().map(|d| d.id.clone()), outputs)
        };
        let Some(mic) = mic else { return self.warn("Aucun micro trouvé") };
        if outputs.is_empty() {
            return self.warn("Choisis une sortie ou active « M'écouter »");
        }

        self.halt(&mut slot);
        let number = self.engine_number.load(Relaxed);
        let core = self.clone();
        let listener = move |event| match event {
            EngineEvent::Glitched(what) => core.warn(format!("Petit souci audio corrigé : {what}")),
            // Stopping waits for the audio threads, so it cannot be done from one of them.
            EngineEvent::Faulted(message) => core.run(move |c| {
                let mut slot = c.engine.lock().unwrap_or_else(|e| e.into_inner());
                if c.engine_number.load(Relaxed) != number {
                    return;
                }
                c.halt(&mut slot);
                c.refresh_tray();
                c.warn(format!("Erreur audio : {message}"));
            }),
        };
        let outputs: Vec<&str> = outputs.iter().map(String::as_str).collect();
        match Engine::start(&mic, &outputs, self.bank.clone(), self.sounds.clone(), self.live.clone(), Arc::new(listener)) {
            Ok(engine) => {
                let rate = engine.rate;
                *slot = Some(engine);
                let mut state = self.state();
                state.running = Some(rate);
                let khz = (rate as f64 / 100.0).round() / 10.0;
                state.set_status(format!("En direct · {khz} kHz").replace('.', ","), Mood::Good);
                drop(state);
                self.prepare_clips(rate);
            }
            Err(e) => self.warn(format!("Impossible de démarrer : {e}")),
        }
        drop(slot);
        self.refresh_tray();
    }

    /// Decodes the pads in the background so they play at once.
    fn prepare_clips(self: &Arc<Self>, rate: u32) {
        let clips: Vec<Arc<Clip>> = self.state().boards.iter().flat_map(|b| b.clips.clone()).collect();
        self.run(move |c| {
            for clip in clips {
                if c.state().running != Some(rate) {
                    return;
                }
                // Long music is decoded when first played, so memory stays small at start.
                let size = clip.path().and_then(|p| p.metadata().ok()).map_or(0, |m| m.len());
                if size <= 3_000_000 {
                    let _ = clip.samples(rate); // a failure is reported when the pad is played
                }
            }
        });
    }

    // ---------------------------------------------------------------- playing sounds

    /// Plays a pad; a second click pauses it, a third one resumes from the same place (handy for music).
    pub fn play(self: &Arc<Self>, clip: Arc<Clip>) {
        let Some(rate) = self.state().running else {
            return self.warn("Démarre VoxForge pour jouer un son");
        };
        if self.sounds.is_playing(clip.id) {
            return if self.sounds.toggle_pause(clip.id) {
                self.set_status(format!("En pause · {}", clip.name), Mood::Neutral);
            } else {
                self.set_status(format!("En direct · {}", clip.name), Mood::Good);
            };
        }
        let ready = clip.is_ready(rate);
        if ready {
            if let Ok(samples) = clip.samples(rate) {
                self.sounds.play(&clip, samples);
                return self.redraw();
            }
        }
        self.set_status(format!("Chargement de « {} »…", clip.name), Mood::Neutral);
        self.run(move |c| match clip.samples(rate) {
            Ok(samples) if c.state().running == Some(rate) => {
                c.sounds.play(&clip, samples);
                c.set_status(format!("En direct · {}", clip.name), Mood::Good);
            }
            Ok(_) => {}
            Err(e) => c.warn(format!("Son illisible : {e}")),
        });
    }

    pub fn toggle_pause_sounds(&self) {
        if self.sounds.state() != PlayState::Silent {
            let paused = self.sounds.toggle_pause_all();
            let mood = self.state().live_mood();
            self.set_status(if paused { "Sons en pause" } else { "Sons repris" }, mood);
        }
    }

    // ---------------------------------------------------------------- soundboards

    pub fn select_board(&self, id: u64) {
        let mut state = self.state();
        state.board = id;
        state.settings.board = state.current_board().map(|b| b.name.clone());
    }

    pub fn new_board(self: &Arc<Self>) {
        self.run(|c| {
            if let Some(name) = c.ask_text("Nouvelle soundboard", "Nom de la soundboard :", "Ma soundboard") {
                c.create_board(&name, true);
            }
        });
    }

    fn create_board(&self, name: &str, select: bool) -> Option<u64> {
        match boards::create(name) {
            Ok(board) => {
                let id = board.id;
                self.state().boards.push(board);
                if select {
                    self.select_board(id);
                }
                self.redraw();
                Some(id)
            }
            Err(e) => {
                self.warn(format!("Impossible de créer la soundboard : {e}"));
                None
            }
        }
    }

    pub fn import_folder(self: &Arc<Self>) {
        self.run(|c| {
            let dialog = rfd::FileDialog::new().set_title("Choisis un dossier de sons à importer").set_parent(&c.window);
            let Some(folder) = dialog.pick_folder() else { return };
            let files = boards::sound_files(&folder);
            if files.is_empty() {
                return c.warn("Aucun son trouvé dans ce dossier");
            }
            if let Some(board) = c.create_board(&boards::file_name(&folder), true) {
                c.import_files(board, files);
            }
        });
    }

    pub fn rename_board(self: &Arc<Self>) {
        self.run(|c| {
            let Some(board) = c.state().current_board().filter(|b| !b.is_built_in()).cloned() else { return };
            let Some(name) = c.ask_text("Renommer", "Nouveau nom :", &board.name) else { return };
            c.stop_board(&board);
            match boards::rename(&board, &name) {
                Ok(renamed) => {
                    let mut state = c.state();
                    move_board_hotkeys(state.settings.hotkeys.get_or_insert_default(), &board.name, Some(&renamed.name));
                    if state.board == board.id {
                        state.settings.board = Some(renamed.name.clone());
                    }
                    if let Some(slot) = state.boards.iter_mut().find(|b| b.id == board.id) {
                        *slot = renamed;
                    }
                }
                Err(e) => c.warn(format!("Impossible de renommer : {e}")),
            }
            c.apply_hotkeys();
            let running = c.state().running;
            if let Some(rate) = running {
                c.prepare_clips(rate);
            }
        });
    }

    pub fn delete_board(self: &Arc<Self>) {
        self.run(|c| {
            let Some(board) = c.state().current_board().filter(|b| !b.is_built_in()).cloned() else { return };
            let message = format!(
                "Supprimer la soundboard « {} » et ses {} son(s) ?\nLes fichiers d'origine ne sont pas touchés, seulement les copies de VoxForge.",
                board.name,
                board.clips.len()
            );
            if !c.confirm("Supprimer la soundboard", message, "Annuler", "Supprimer") {
                return;
            }
            c.stop_board(&board);
            if let Err(e) = boards::delete(&board) {
                return c.warn(format!("Impossible de supprimer : {e}"));
            }
            {
                let mut state = c.state();
                state.boards.retain(|b| b.id != board.id);
                move_board_hotkeys(state.settings.hotkeys.get_or_insert_default(), &board.name, None);
                if state.board == board.id {
                    state.board = state.boards.first().map_or(0, |b| b.id);
                    state.settings.board = state.current_board().map(|b| b.name.clone());
                }
            }
            c.apply_hotkeys();
        });
    }

    fn stop_board(&self, board: &Board) {
        board.clips.iter().for_each(|clip| self.sounds.stop(clip.id));
    }

    pub fn add_sounds(self: &Arc<Self>) {
        self.run(|c| {
            let Some(board) = c.state().current_board().filter(|b| !b.is_built_in()).map(|b| b.id) else { return };
            let dialog = rfd::FileDialog::new()
                .set_title("Ajouter des sons")
                .add_filter("Sons", &boards::EXTENSIONS)
                .add_filter("Tous les fichiers", &["*"])
                .set_parent(&c.window);
            if let Some(files) = dialog.pick_files() {
                c.import_files(board, files);
            }
        });
    }

    /// Files and folders dropped on the window.
    pub fn drop_files(self: &Arc<Self>, paths: Vec<PathBuf>) {
        let Some(board) = self.state().current_board().filter(|b| !b.is_built_in()).map(|b| b.id) else {
            return self.warn("Choisis une de tes soundboards pour y déposer des sons");
        };
        self.run(move |c| {
            let files = paths.into_iter().flat_map(|p| if p.is_dir() { boards::sound_files(&p) } else { vec![p] });
            let files: Vec<PathBuf> = files.filter(|p| boards::is_sound_file(p)).collect();
            if files.is_empty() {
                return c.warn("Aucun fichier son reconnu");
            }
            c.import_files(board, files);
        });
    }

    fn import_files(self: &Arc<Self>, board: u64, files: Vec<PathBuf>) {
        let (mut added, mut failed) = (0, Vec::new());
        for (i, file) in files.iter().enumerate() {
            self.set_status(format!("Ajout des sons… {}/{}", i + 1, files.len()), Mood::Neutral);
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            match self.import(board, file, &name) {
                Ok(_) => added += 1,
                Err(_) => failed.push(boards::file_name(file)),
            }
        }
        self.apply_hotkeys();
        let name = self.state().boards.iter().find(|b| b.id == board).map_or(String::new(), |b| b.name.clone());
        if failed.is_empty() {
            self.set_status(format!("{added} son(s) ajouté(s) à « {name} »"), Mood::Good);
        } else {
            self.warn(format!("{added} son(s) ajouté(s), illisible(s) : {}", failed.join(", ")));
        }
    }

    /// Copies one sound into a board and shows its pad.
    fn import(&self, board: u64, file: &Path, name: &str) -> Result<Arc<Clip>, String> {
        let folder = self.state().boards.iter().find(|b| b.id == board).and_then(|b| b.folder.clone());
        let folder = folder.ok_or("la soundboard n'existe plus")?;
        let clip = boards::import(&folder, file, name, self.rate())?;
        if let Some(board) = self.state().boards.iter_mut().find(|b| b.id == board) {
            board.clips.push(clip.clone());
        }
        self.redraw();
        Ok(clip)
    }

    pub fn remove_clip(self: &Arc<Self>, clip: Arc<Clip>) {
        let Some(path) = clip.path().map(Path::to_path_buf) else {
            return self.set_status("Les sons intégrés ne peuvent pas être retirés", Mood::Neutral);
        };
        self.sounds.stop(clip.id);
        self.run(move |c| {
            if let Err(e) = std::fs::remove_file(&path).or_else(|e| if path.exists() { Err(e) } else { Ok(()) }) {
                return c.warn(format!("Impossible de retirer ce son : {e}"));
            }
            {
                let mut state = c.state();
                state.settings.hotkeys.get_or_insert_default().remove(&pad_target(&clip));
                state.boards.iter_mut().for_each(|b| b.clips.retain(|other| other.id != clip.id));
            }
            c.apply_hotkeys();
        });
    }

    // ---------------------------------------------------------------- sounds from links

    pub fn add_link(self: &Arc<Self>) {
        self.run(|c| {
            let Some(board) = c.state().current_board().filter(|b| !b.is_built_in()).map(|b| b.id) else { return };
            if c.state().download.is_some() {
                return;
            }
            let copied = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text()).unwrap_or_default();
            let copied = copied.trim();
            let kind = DialogKind::Text {
                value: if net::parse(copied).is_some() { copied.into() } else { String::new() },
                hint: "Un lien direct vers un fichier son (.mp3, .wav, .m4a…) marche tout de suite. Pour YouTube, SoundCloud ou \
                       TikTok, VoxForge utilise l'outil gratuit yt-dlp s'il est installé. Le son est ensuite enregistré dans cette \
                       soundboard.",
                ok: "Télécharger",
            };
            let Answer::Text(url) = c.ask("Ajouter depuis un lien", "Colle le lien du son ou de la musique :", kind) else { return };
            if net::parse(&url).is_none() {
                return c.warn("Ce n'est pas un lien web (http:// ou https://)");
            }
            for attempt in 0..2 {
                let (message, missing) = match c.download_link(board, &url) {
                    Err(LinkError::NeedsPageTool) => (
                        "Ce lien mène à une page (vidéo, musique en ligne), pas directement à un fichier son.\n\n\
                         Pour ces sites, VoxForge s'appuie sur yt-dlp, un outil gratuit et open source. « Installer yt-dlp » \
                         l'installe avec winget, l'installeur de Windows : une fenêtre de commande s'ouvre, réponds « Y » si elle te \
                         demande d'accepter. Le lien est ensuite retenté tout seul.\n\n\
                         Un lien direct vers un .mp3 ou un .wav marche sans rien installer."
                            .to_string(),
                        true,
                    ),
                    Err(LinkError::PageToolFailed(reason)) => (
                        format!(
                            "yt-dlp n'a pas pu récupérer ce son :\n{reason}\n\nLes sites vidéo changent souvent : mettre yt-dlp à \
                             jour règle la plupart des erreurs. Le lien est ensuite retenté tout seul."
                        ),
                        false,
                    ),
                    _ => return,
                };
                let fix = if missing { "Installer yt-dlp" } else { "Mettre à jour yt-dlp" };
                if attempt > 0 || !c.confirm("Ajouter depuis un lien", message, "Fermer", fix) || !c.install_page_tool(!missing) {
                    return;
                }
            }
        });
    }

    /// Downloads and adds one link, and tells the user how it went.
    fn download_link(self: &Arc<Self>, board: u64, url: &str) -> Result<(), LinkError> {
        static NUMBER: AtomicUsize = AtomicUsize::new(0);
        let number = NUMBER.fetch_add(1, Relaxed);
        let temp = std::env::temp_dir().join("VoxForge").join("Downloads").join(format!("{}-{number}", std::process::id()));
        let cancel = Cancel::default();
        self.state().download =
            Some(Download { text: format!("Téléchargement de {url}"), progress: 0.0, cancel: cancel.clone() });
        self.redraw();
        let show = |progress: f32, text: Option<String>| {
            if let Some(download) = &mut self.state().download {
                download.progress = progress;
                download.text = text.unwrap_or(std::mem::take(&mut download.text));
            }
            self.redraw();
        };
        let result = links::download(url, &temp, &cancel, &|p| show(p, None)).and_then(|file| {
            let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            show(1.0, Some(format!("Préparation de « {name} »…")));
            self.import(board, &file, &name).map_err(LinkError::Other)
        });
        let _ = std::fs::remove_dir_all(&temp);
        self.state().download = None;
        match &result {
            Ok(clip) => {
                self.apply_hotkeys();
                self.set_status(format!("« {} » ajouté à la soundboard", clip.name), Mood::Good);
            }
            Err(LinkError::Cancelled) => self.set_status("Téléchargement annulé", Mood::Neutral),
            Err(LinkError::NeedsPageTool) => self.warn("Lien de page web : yt-dlp est nécessaire pour ce site"),
            Err(e) => self.warn(format!("Lien impossible : {e}")),
        }
        result.map(|_| ())
    }

    pub fn cancel_download(&self) {
        if let Some(download) = &self.state().download {
            download.cancel.store(true, Relaxed);
        }
    }

    /// Runs winget for yt-dlp after the user clicked the button. True when yt-dlp is there afterwards.
    fn install_page_tool(&self, update: bool) -> bool {
        self.set_status(if update { "Mise à jour de yt-dlp…" } else { "Installation de yt-dlp…" }, Mood::Neutral);
        self.state().installing_tool = true;
        let result = links::install_page_tool(update);
        self.state().installing_tool = false;
        match result {
            Ok(true) => {
                self.set_status(if update { "yt-dlp à jour, nouvel essai…" } else { "yt-dlp installé, nouvel essai…" }, Mood::Good);
                return true;
            }
            Ok(false) => self.warn("yt-dlp n'a pas été installé"),
            Err(e) => {
                self.warn(format!("Installation de yt-dlp impossible : {e}"));
                let message = format!("Installation automatique impossible : {e}\n\nOuvrir la page de yt-dlp pour l'installer à la main ?");
                if self.confirm("yt-dlp", message, "Fermer", "Ouvrir la page") {
                    shell::open_page("https://github.com/yt-dlp/yt-dlp#installation");
                }
            }
        }
        false
    }

    // ---------------------------------------------------------------- sources

    pub fn warn_short_search(&self) {
        self.warn("Tape au moins 2 lettres pour chercher");
    }

    /// Lists something new on the Sources page.
    pub fn browse(self: &Arc<Self>, request: Request) {
        let title = match &request {
            Request::Shelf(site, key) => {
                let shelves = SITES.iter().find(|s| s.site == *site).map_or(&[][..], |s| s.shelves);
                shelves.iter().find(|s| s.0 == *key).map_or("", |s| s.1).to_string()
            }
            Request::Search(site, query) => format!("« {query} » sur {}", site.name()),
            Request::Board(board) => board.name.clone(),
        };
        {
            let mut state = self.state();
            if let Request::Shelf(site, _) | Request::Search(site, _) = &request {
                state.sources.site = *site;
                state.sources.before_board = None;
            }
            state.sources.listing = Listing {
                request: Some(request),
                title,
                hint: String::new(),
                sounds: Vec::new(),
                boards: Vec::new(),
                has_more: false,
                empty: None,
                page: 0,
            };
        }
        self.stop_preview();
        self.more_results();
    }

    /// Opens a soundboard from the results; `scroll` is where to come back to.
    pub fn open_remote_board(self: &Arc<Self>, board: RemoteBoard, scroll: f32) {
        {
            let mut state = self.state();
            state.sources.before_board = Some(Box::new((state.sources.listing.clone(), scroll)));
        }
        self.browse(Request::Board(board));
    }

    pub fn back_from_board(&self) {
        self.stop_preview();
        let mut state = self.state();
        if let Some(before) = state.sources.before_board.take() {
            state.sources.cancel.store(true, Relaxed);
            state.sources.loading = false;
            state.sources.listing = before.0;
            state.sources.scroll_to = Some(before.1);
        }
    }

    /// Fetches the next page of the current list.
    pub fn more_results(self: &Arc<Self>) {
        let cancel = Cancel::default();
        let (request, page) = {
            let mut state = self.state();
            // A newer request replaces the one under way.
            std::mem::replace(&mut state.sources.cancel, cancel.clone()).store(true, Relaxed);
            state.sources.loading = true;
            let listing = &mut state.sources.listing;
            listing.hint = "Chargement…".into();
            let Some(request) = listing.request.clone() else { return };
            (request, listing.page + 1)
        };
        self.run(move |c| {
            let result = sources::fetch(&request, page, &cancel);
            let mut state = c.state();
            if cancel.load(Relaxed) {
                return;
            }
            let site = state.sources.site.name();
            state.sources.loading = false;
            let first = page == 1;
            if first {
                state.sources.scroll_to = Some(0.0);
            }
            let listing = &mut state.sources.listing;
            let mut needs_tool = false;
            match result {
                Ok(found) => {
                    listing.page = page;
                    listing.has_more = found.has_more && !found.sounds.is_empty();
                    let mut known: HashSet<String> = listing.sounds.iter().map(|i| i.sound.url.clone()).collect();
                    let fresh = found.sounds.into_iter().filter(|s| known.insert(s.url.clone()));
                    listing.sounds.extend(fresh.map(|s| RemoteItem { sound: Arc::new(s), adding: Adding::No }));
                    listing.boards.extend(found.boards);
                    listing.hint = summary(listing, &request);
                    if listing.sounds.is_empty() && listing.boards.is_empty() {
                        listing.empty = Some(match &request {
                            Request::Search(_, query) => {
                                format!("Aucun résultat pour « {query} » sur {site}. Essaie un autre mot ou un autre site.")
                            }
                            _ => "Rien à afficher ici pour le moment.".into(),
                        });
                    }
                }
                Err(e) => {
                    needs_tool = matches!(e, LinkError::NeedsPageTool);
                    let problem = if needs_tool {
                        "Les musiques passent par yt-dlp, un outil gratuit qui n'est pas encore installé.".to_string()
                    } else {
                        format!("{site} ne répond pas à VoxForge : {e}")
                    };
                    if first {
                        listing.hint.clear();
                        listing.empty = Some(problem);
                    } else {
                        // What is already listed stays, and the button can be tried again.
                        listing.hint = summary(listing, &request);
                        state.set_status(problem.replace('\n', " "), Mood::Warning);
                    }
                }
            }
            drop(state);
            c.redraw();
            let message = "Pour chercher et télécharger des musiques, VoxForge utilise yt-dlp, un outil gratuit et open source.\n\n\
                           « Installer yt-dlp » l'installe avec winget (une fenêtre de commande s'ouvre : réponds « Y » si elle le \
                           demande), puis la recherche reprend toute seule.";
            if needs_tool && c.confirm("Musiques", message, "Plus tard", "Installer yt-dlp") && c.install_page_tool(false) {
                let still_wanted = !cancel.load(Relaxed);
                if still_wanted {
                    c.browse(request);
                }
            }
        });
    }

    pub fn toggle_preview(self: &Arc<Self>, sound: Arc<RemoteSound>) {
        let same = self.state().sources.previewing.as_deref() == Some(&sound.url);
        self.stop_preview();
        if same {
            return;
        }
        self.state().sources.previewing = Some(sound.url.clone());
        self.run(move |c| {
            let samples = sources::cached_file(&sound)
                .map_err(|e| e.to_string())
                .and_then(|file| crate::audio::decode::decode(&file, USUAL_RATE));
            let ended = c.clone();
            let url = sound.url.clone();
            let finished = move |error: Option<String>| ended.end_preview(&url, error);
            match samples {
                Ok(samples) => {
                    let mut slot = c.preview.lock().unwrap_or_else(|e| e.into_inner());
                    // The user may have moved on while it was downloading.
                    if c.state().sources.previewing.as_deref() == Some(&sound.url) {
                        let volume = c.sounds.volume().clamp(0.0, 1.5);
                        *slot = Some(Preview::play(Arc::new(samples), USUAL_RATE, volume, finished));
                    }
                }
                Err(e) => c.end_preview(&sound.url, Some(e)),
            }
        });
    }

    fn end_preview(&self, url: &str, error: Option<String>) {
        let mut state = self.state();
        if state.sources.previewing.as_deref() == Some(url) {
            state.sources.previewing = None;
            if let Some(e) = error {
                state.set_status(format!("Écoute impossible : {e}"), Mood::Warning);
            }
        }
        drop(state);
        self.redraw();
    }

    pub fn stop_preview(&self) {
        self.state().sources.previewing = None;
        *self.preview.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn add_remote(self: &Arc<Self>, sound: Arc<RemoteSound>) {
        let Some((board, name)) = self.state().target().map(|b| (b.id, b.name.clone())) else {
            return self.warn("Crée d'abord une soundboard dans l'onglet Soundboards");
        };
        self.run(move |c| match c.import_remote(&sound, board) {
            Ok(()) => {
                c.apply_hotkeys();
                c.set_status(format!("« {} » ajouté à « {name} »", sound.name), Mood::Good);
            }
            Err(e) => c.warn(format!("« {} » non ajouté : {e}", sound.name)),
        });
    }

    fn import_remote(&self, sound: &RemoteSound, board: u64) -> Result<(), String> {
        let name = sources::pad_name(&sound.name);
        let there = self.state().boards.iter().any(|b| b.id == board && b.has_sound_named(&name));
        if there {
            self.state().remote(&sound.url, Adding::Done);
            self.redraw();
            return Ok(());
        }
        self.state().remote(&sound.url, Adding::Running);
        self.redraw();
        let result =
            sources::cached_file(sound).map_err(|e| e.to_string()).and_then(|file| self.import(board, &file, &name).map(|_| ()));
        self.state().remote(&sound.url, if result.is_ok() { Adding::Done } else { Adding::Failed });
        self.redraw();
        result
    }

    /// Adds every listed sound. A whole soundboard from a site becomes a board of its own, named like it.
    pub fn add_all_remote(self: &Arc<Self>) {
        self.run(|c| {
            let (items, opened, target) = {
                let state = c.state();
                let listing = &state.sources.listing;
                let items = listing.sounds.iter().filter(|i| can_add(i)).map(|i| i.sound.clone());
                let opened = match &listing.request {
                    Some(Request::Board(board)) => Some(boards::clean(&board.name, 60, "Soundboard")),
                    _ => None,
                };
                let same_name = |b: &&Board| {
                    !b.is_built_in() && opened.as_ref().is_some_and(|name| b.name.to_lowercase() == name.to_lowercase())
                };
                let target = match &opened {
                    Some(_) => state.boards.iter().find(same_name),
                    None => state.target(),
                };
                (items.collect::<Vec<_>>(), opened.clone(), target.map(|b| (b.id, b.name.clone())))
            };
            if items.is_empty() {
                return;
            }
            let (board, name) = match (target, opened) {
                (Some(target), _) => target,
                (None, Some(name)) => match c.create_board(&name, false) {
                    Some(id) => (id, name),
                    None => return,
                },
                (None, None) => return c.warn("Crée d'abord une soundboard dans l'onglet Soundboards"),
            };
            let whole_board = matches!(c.state().sources.listing.request, Some(Request::Board(_)));
            let question = format!("Ajouter les {} sons de la liste à « {name} » ?", items.len());
            if !whole_board && items.len() > 15 && !c.confirm("Tout ajouter", question, "Annuler", "Ajouter") {
                return;
            }
            let total = items.len();
            {
                let mut state = c.state();
                if state.sources.adding_all.is_some() {
                    return;
                }
                state.sources.adding_all = Some((0, total));
            }
            c.redraw();
            let (next, failed) = (AtomicUsize::new(0), AtomicUsize::new(0));
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| {
                        while let Some(sound) = items.get(next.fetch_add(1, Relaxed)) {
                            if c.import_remote(sound, board).is_err() {
                                failed.fetch_add(1, Relaxed);
                            }
                            if let Some((done, _)) = &mut c.state().sources.adding_all {
                                *done += 1;
                            }
                        }
                    });
                }
            });
            c.state().sources.adding_all = None;
            c.apply_hotkeys();
            let failed = failed.into_inner();
            let added = total - failed;
            if failed == 0 {
                let s = plural(added);
                c.set_status(format!("{added} son{s} ajouté{s} à « {name} » (onglet Soundboards)"), Mood::Good);
            } else {
                c.warn(format!("{added} ajouté(s) à « {name} », {failed} illisible(s)"));
            }
        });
    }

    // ---------------------------------------------------------------- virtual cable

    pub fn install_cable(self: &Arc<Self>) {
        let label = |text: String| {
            self.state().cable_work = Some(text);
            self.redraw();
        };
        label("Téléchargement…".into());
        self.run(|c| {
            let progress = |p: f32| {
                c.state().cable_work = Some(format!("Téléchargement… {:.0} %", p * 100.0));
                c.redraw();
            };
            let result = cable::download_and_run(&progress);
            c.state().cable_work = None;
            match result {
                Ok(true) => {
                    c.set_status("Installeur VB-Cable lancé : clique « Install Driver », puis redémarre le PC", Mood::Good);
                    let steps = "L'installeur officiel de VB-Cable est ouvert.\n\n1. Clique sur « Install Driver ».\n2. Redémarre le \
                                 PC quand c'est fini.\n3. Rouvre VoxForge : la sortie « CABLE Input » sera choisie toute seule.\n4. Dans \
                                 Discord / OBS / ton jeu, prends le micro « CABLE Output ».";
                    // "No output" was only right while there was no cable.
                    c.state().settings.output_id = None;
                    c.ask("Câble virtuel", steps, DialogKind::Buttons(vec!["Compris"]));
                }
                Ok(false) => c.warn("Installation du câble annulée"),
                Err(e) => {
                    c.warn(format!("Installation impossible : {e}"));
                    let message = format!("{e}\n\nOuvrir la page officielle de VB-Cable pour l'installer à la main ?");
                    if c.confirm("Câble virtuel", message, "Fermer", "Ouvrir la page") {
                        shell::open_page(cable::HOME_PAGE);
                    }
                }
            }
        });
    }

    // ---------------------------------------------------------------- updates

    /// Checks shortly after start, then every 6 hours.
    fn look_for_updates(self: &Arc<Self>) {
        // A side profile is a test build: it never replaces its own files.
        if PROFILE.is_some() {
            return;
        }
        std::thread::sleep(Duration::from_secs(8));
        loop {
            let wanted = self.state().settings.auto_update;
            if wanted {
                self.check_update(false);
            }
            std::thread::sleep(Duration::from_secs(6 * 3600));
        }
    }

    pub fn set_auto_update(self: &Arc<Self>, on: bool) {
        self.state().settings.auto_update = on;
        self.run(move |c| {
            c.save();
            if on && PROFILE.is_none() {
                c.check_update(false);
            }
        });
    }

    /// Looks for a newer release and downloads it. `manual` when the user asked for it.
    pub fn check_update(&self, manual: bool) {
        {
            let mut state = self.state();
            if state.checking_update || state.ready_update.is_some() {
                return;
            }
            state.checking_update = true;
        }
        let say = |text: String| {
            self.state().update_text = text;
            self.redraw();
        };
        say("Recherche d'une nouvelle version…".into());
        let result = updater::check().and_then(|found| {
            let Some(update) = found else { return Ok(None) };
            let version = update.version;
            let folder = updater::download(&update, &|p| say(format!("Téléchargement de la v{version}… {:.0} %", p * 100.0)))?;
            Ok(Some((update, folder)))
        });
        self.state().checking_update = false;
        match result {
            Ok(None) => {
                say(format!("Tu as la dernière version (v{}).", Version::current()));
                if manual {
                    self.set_status("VoxForge est à jour", Mood::Good);
                }
            }
            Ok(Some((update, folder))) => {
                let version = update.version;
                self.state().ready_update = Some((update, folder));
                say(format!("La v{version} est prête : elle s'installe quand tu quittes VoxForge."));
                self.set_status(format!("Mise à jour v{version} prête"), Mood::Good);
                self.notify("Mise à jour prête", &format!("VoxForge v{version} s'installera quand tu quitteras l'appli."));
            }
            Err(e) => {
                say(format!("Vérification impossible : {e}"));
                if manual {
                    self.warn(format!("Mise à jour impossible : {e}"));
                }
            }
        }
    }

    /// Installs the downloaded update now and starts the new version.
    pub fn apply_update(self: &Arc<Self>) {
        self.run(|c| {
            let Some((_, folder)) = c.state().ready_update.clone() else { return };
            match updater::install(&folder) {
                Ok(exe) => c.quit(Some(exe)),
                Err(e) => c.warn(format!("Mise à jour impossible : {e}")),
            }
        });
    }
}

pub fn can_add(item: &RemoteItem) -> bool {
    matches!(item.adding, Adding::No | Adding::Failed)
}

impl Site {
    pub fn name(self) -> &'static str {
        SITES.iter().find(|s| s.site == self).map_or("", |s| s.name)
    }
}

/// "3 soundboards · 12 sons · …", shown under the title of a list.
fn summary(listing: &Listing, request: &Request) -> String {
    let music = matches!(request, Request::Shelf(Site::Music, _) | Request::Search(Site::Music, _));
    let (boards, sounds) = (listing.boards.len(), listing.sounds.len());
    let mut parts = Vec::new();
    if boards > 0 {
        parts.push(format!("{boards} soundboard{}", plural(boards)));
    }
    if sounds > 0 {
        parts.push(format!("{sounds} {}{}", if music { "musique" } else { "son" }, plural(sounds)));
    }
    if parts.is_empty() {
        return String::new();
    }
    parts.push(
        match (sounds, music) {
            (0, _) => "clique sur une soundboard pour voir ses sons",
            (_, true) => "▶ pour écouter (quelques secondes de téléchargement), + pour l'ajouter et la jouer",
            _ => "▶ pour écouter, + pour ajouter",
        }
        .into(),
    );
    parts.join(" · ")
}

fn load_boards(state: &mut State) {
    match boards::load_all() {
        Ok(boards) => state.boards = boards,
        Err(e) => state.set_status(format!("Soundboards illisibles : {e}"), Mood::Warning),
    }
    if state.boards.iter().all(Board::is_built_in) {
        state.boards.extend(boards::create("Mes sons"));
    }
    let wanted = state.boards.iter().find(|b| Some(&b.name) == state.settings.board.as_ref()).or(state.boards.first());
    state.board = wanted.map_or(0, |b| b.id);
}

/// Pad hotkeys name the board: they follow it when it is renamed, and go away with it.
fn move_board_hotkeys(hotkeys: &mut BTreeMap<String, String>, old: &str, new: Option<&str>) {
    let prefix = format!("pad:{old}\\");
    for (target, hotkey) in std::mem::take(hotkeys) {
        let file = target.get(..prefix.len()).filter(|start| start.to_lowercase() == prefix.to_lowercase()).map(|_| &target[prefix.len()..]);
        match (file, new) {
            (None, _) => _ = hotkeys.insert(target, hotkey),
            (Some(file), Some(new)) => _ = hotkeys.insert(format!("pad:{new}\\{file}"), hotkey),
            (Some(_), None) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_hotkeys_follow_their_board() {
        let map = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
        let mut hotkeys = map(&[(r"pad:Mes sons\a.mp3", "0:F1"), (r"pad:Mes sons 2\a.mp3", "0:F2"), ("voice:Démon", "0:F3")]);
        move_board_hotkeys(&mut hotkeys, "mes sons", Some("Été"));
        assert_eq!(hotkeys, map(&[(r"pad:Été\a.mp3", "0:F1"), (r"pad:Mes sons 2\a.mp3", "0:F2"), ("voice:Démon", "0:F3")]));
        move_board_hotkeys(&mut hotkeys, "Été", None);
        assert_eq!(hotkeys, map(&[(r"pad:Mes sons 2\a.mp3", "0:F2"), ("voice:Démon", "0:F3")]));
    }

    #[test]
    fn built_in_pads_keep_their_hotkey_names() {
        assert_eq!(pad_target(&Clip::synth("Bip", |_| vec![])), "pad:builtin/Bip");
        assert_eq!(pad_target(&Clip::from_file(boards::ROOT.join("Mes sons").join("a b.mp3"))), r"pad:Mes sons\a b.mp3");
    }
}

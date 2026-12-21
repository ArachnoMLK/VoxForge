//! The VoxForge window. It draws what `Core` knows and passes clicks on to it.
//! The state is locked only to copy what a page needs, never while a method of `Core` is called.

use crate::audio::soundboard::{Clip, PlayState};
use crate::audio::voices::VOICES;
use crate::core::{can_add, pad_target, voice_target, Adding, Answer, Core, Dialog, DialogKind, Mood, ACTIONS};
use crate::hotkey::{self, Hotkey};
use crate::settings::PROFILE;
use crate::shell::InstanceLock;
use crate::sources::{Request, SITES};
use crate::theme::{self, button, font, icon, Fill, Weight, ACCENT, MUTED, TEXT};
use crate::window::Window;
use eframe::egui::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SIDEBAR: f32 = 248.0;
const TITLE_BAR: f32 = 40.0;
/// Room for a scroll bar on the right of its content.
const SCROLL_BAR: f32 = 12.0;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Voices,
    Effects,
    Sounds,
    Sources,
    Settings,
}

/// Page, saved name, icon, title and subtitle.
const PAGES: [(Page, &str, &str, &str, &str); 5] = [
    (Page::Voices, "voices", icon::VOICE, "Voix", "Choisis une voix, elle s'applique tout de suite."),
    (Page::Effects, "effects", icon::EFFECTS, "Effets", "Règle chaque effet à la main, ou combine-les."),
    (Page::Sounds, "sounds", icon::SOUNDS, "Soundboards", "Joue des sons et des musiques dans ta voix."),
    (Page::Sources, "sources", icon::GLOBE, "Sources", "Trouve des sons et des soundboards sur Internet et ajoute-les en un clic."),
    (Page::Settings, "settings", icon::SETTINGS, "Réglages", "Micro, sortie, câble virtuel et raccourcis."),
];

pub struct App {
    core: Arc<Core>,
    page: Page,
    page_since: Instant,
    /// What the main list shows, and since when: a change slides it in.
    list: (String, Instant),
    /// Voice category shown; `None` for all.
    category: Option<&'static str>,
    search: String,
    sources_opened: bool,
    meters: [f32; 2],
    dialog: DialogInput,
}

/// What the user is typing in the open dialog.
#[derive(Default)]
struct DialogInput {
    id: u64,
    text: String,
    keys: KeyWatcher,
    hotkey: String,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, instance: InstanceLock) -> Option<Self> {
        theme::install(&cc.egui_ctx);
        let core = Core::start(cc.egui_ctx.clone(), Window::of(cc)?, instance);
        let saved = core.state().settings.page.clone();
        let page = PAGES.iter().find(|p| Some(p.1) == saved.as_deref()).map_or(Page::Voices, |p| p.0);
        Some(Self {
            core,
            page,
            page_since: Instant::now(),
            list: (String::new(), Instant::now()),
            category: None,
            search: String::new(),
            sources_opened: false,
            meters: [0.0; 2],
            dialog: DialogInput::default(),
        })
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.viewport().close_requested()) {
            // The core hides the window, or ends the app itself once everything is put away.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.core.close_window();
        }
        if self.core.is_shown() && self.core.state().running.is_some() {
            ctx.request_repaint_after(Duration::from_millis(33));
        }

        let window = ctx.content_rect();
        ui.painter().rect_filled(window, 0.0, theme::BG);
        ui.painter().rect_filled(window.with_max_x(window.left() + SIDEBAR), 0.0, theme::SIDE);
        self.title_bar(ui, window.with_max_y(window.top() + TITLE_BAR));
        let sidebar = Rect::from_min_max(window.min + vec2(14.0, 50.0), pos2(window.left() + SIDEBAR - 14.0, window.bottom() - 16.0));
        child(ui, sidebar, |ui| self.sidebar(ui));

        let content = Rect::from_min_max(window.min + vec2(SIDEBAR + 34.0, 44.0), window.max - vec2(34.0, 0.0));
        child(ui, content.with_max_y(content.top() + 60.0), |ui| self.page_header(ui));
        let body = content.with_min_y(content.top() + 74.0);
        // The page and the main list slide in when they change.
        slide_in(ui, body, self.page_since, |ui| match self.page {
            Page::Voices => self.voices(ui),
            Page::Effects => self.effects(ui),
            Page::Sounds => self.soundboards(ui),
            Page::Sources => self.sources(ui),
            Page::Settings => self.settings(ui),
        });
        self.dialogs(&ctx);
        resize_edges(ui, window);
    }

    fn clear_color(&self, _visuals: &Visuals) -> [f32; 4] {
        theme::BG.to_normalized_gamma_f32()
    }
}

/// Draws at a fixed place, cut at its edges. What follows in `ui` is not moved.
fn child<R>(ui: &mut Ui, rect: Rect, content: impl FnOnce(&mut Ui) -> R) -> R {
    let mut inside = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)));
    // Room for outlines and glows, and for scroll bars on the sides.
    inside.set_clip_rect(rect.expand2(vec2(SCROLL_BAR, 2.0)).intersect(ui.clip_rect()));
    content(&mut inside)
}

fn slide_in(ui: &mut Ui, rect: Rect, since: Instant, content: impl FnOnce(&mut Ui)) {
    let t = (since.elapsed().as_secs_f32() / 0.24).min(1.0);
    let eased = emath::easing::cubic_out(t);
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    child(ui, rect.with_min_y(rect.top() + 16.0 * (1.0 - eased)), |ui| {
        ui.multiply_opacity(eased);
        content(ui);
    });
}

/// Items side by side, continuing on the next line.
fn wrap(ui: &mut Ui, gap: f32, content: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(gap);
        ui.horizontal_wrapped(content);
    });
}

/// A line with content on both ends.
fn both_ends(ui: &mut Ui, height: f32, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.set_min_size(size);
        right(ui);
        ui.add_space(12.0);
        let rest = ui.available_size();
        ui.allocate_ui_with_layout(rest, Layout::left_to_right(Align::Center), left);
    });
}

/// A scrolling part taking the space left, with its bar beside the content.
fn scroll(ui: &mut Ui, id: &str, content: impl FnOnce(&mut Ui)) {
    scroll_from(ui, id, None, content);
}

/// Scrolls to an offset first, if given one. Returns the offset shown.
fn scroll_from(ui: &mut Ui, id: &str, offset: Option<f32>, content: impl FnOnce(&mut Ui)) -> f32 {
    let rect = ui.available_rect_before_wrap();
    child(ui, rect.with_max_x(rect.right() + SCROLL_BAR), |ui| {
        let mut area = ScrollArea::vertical().id_salt(id).auto_shrink(false);
        if let Some(offset) = offset {
            area = area.vertical_scroll_offset(offset);
        }
        area.show(ui, |ui| {
            ui.set_max_width(rect.width());
            content(ui);
        })
        .state
        .clamped_offset()
        .y
    })
}

fn resize_edges(ui: &mut Ui, window: Rect) {
    if ui.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    const EDGE: f32 = 5.0;
    let inner = window.shrink(EDGE);
    let (outside, pressed) = ui.input(|i| (i.pointer.interact_pos().filter(|p| !inner.contains(*p)), i.pointer.primary_pressed()));
    let Some(at) = outside.filter(|p| window.contains(*p)) else { return };
    use ResizeDirection::*;
    // Corners reach a little further along the edges.
    let side = |v: f32, low: f32, high: f32| if v < low + 14.0 { -1 } else if v > high - 14.0 { 1 } else { 0 };
    let (direction, cursor) = match (side(at.x, window.left(), window.right()), side(at.y, window.top(), window.bottom())) {
        (-1, -1) => (NorthWest, CursorIcon::ResizeNwSe),
        (1, 1) => (SouthEast, CursorIcon::ResizeNwSe),
        (1, -1) => (NorthEast, CursorIcon::ResizeNeSw),
        (-1, 1) => (SouthWest, CursorIcon::ResizeNeSw),
        (-1, _) => (West, CursorIcon::ResizeHorizontal),
        (1, _) => (East, CursorIcon::ResizeHorizontal),
        (_, -1) => (North, CursorIcon::ResizeVertical),
        _ => (South, CursorIcon::ResizeVertical),
    };
    ui.ctx().set_cursor_icon(cursor);
    if pressed {
        ui.ctx().send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

impl App {
    // ---------------------------------------------------------------- frame

    fn title_bar(&self, ui: &mut Ui, bar: Rect) {
        let ctx = ui.ctx().clone();
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let grip = ui.interact(bar, Id::unique("title bar"), Sense::click_and_drag());
        if grip.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        } else if grip.drag_started_by(PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }

        child(ui, bar.with_min_x(bar.left() + 18.0), |ui| {
            ui.horizontal_centered(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                theme::logo(ui.painter(), rect);
                ui.add_space(10.0);
                ui.label(RichText::new("VoxForge").font(font(14.0, Weight::Bold)));
                ui.add_space(8.0);
                let profile = PROFILE.as_ref().map_or(String::new(), |p| format!(" · profil {p}"));
                ui.label(RichText::new(format!("v{}{profile}", env!("CARGO_PKG_VERSION"))).size(11.0).color(MUTED));
                let ready = self.core.state().ready_update.as_ref().map(|u| u.0.version);
                if let Some(version) = ready {
                    ui.add_space(14.0);
                    let text = format!("Mettre à jour (v{version})");
                    if button(icon::DOWNLOAD, &text).primary().small().tip("Installe la nouvelle version et relance VoxForge").show(ui) {
                        self.core.apply_update();
                    }
                }
            });
        });

        let buttons = [
            (icon::CLOSE, "Fermer", ViewportCommand::Close),
            if maximized {
                (icon::RESTORE, "Restaurer", ViewportCommand::Maximized(false))
            } else {
                (icon::MAXIMIZE, "Agrandir", ViewportCommand::Maximized(true))
            },
            (icon::MINIMIZE, "Réduire", ViewportCommand::Minimized(true)),
        ];
        for (i, (glyph, tip, command)) in buttons.into_iter().enumerate() {
            let rect = Rect::from_min_size(pos2(bar.right() - 46.0 * (i + 1) as f32, bar.top()), vec2(46.0, 38.0));
            let response = ui.interact(rect, Id::unique(("caption", i)), Sense::click());
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, tip));
            let (fill, color) = match (response.hovered(), i) {
                (true, 0) => (theme::DANGER, Color32::WHITE),
                (true, _) => (Color32::from_white_alpha(0x1F), TEXT),
                _ => (Color32::TRANSPARENT, MUTED),
            };
            ui.painter().rect_filled(rect, 0.0, fill);
            theme::text_in(ui, rect, Align2::CENTER_CENTER, glyph, font(10.0, Weight::Icon), color, 1);
            if response.clicked() {
                ctx.send_viewport_cmd(command);
            }
        }
    }

    fn open_page(&mut self, page: Page) {
        if self.page == page {
            return;
        }
        self.core.stop_preview();
        self.page = page;
        self.page_since = Instant::now();
        self.core.state().settings.page = PAGES.iter().find(|p| p.0 == page).map(|p| p.1.into());
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        for (page, _, glyph, title, _) in PAGES {
            let selected = self.page == page;
            let (rect, response) = theme::row(ui, title, 42.0, selected);
            let inside = rect.with_min_x(rect.left() + 16.0);
            let colors = if selected { (ACCENT, TEXT) } else { (MUTED, MUTED) };
            theme::text_in(ui, inside, Align2::LEFT_CENTER, glyph, font(16.0, Weight::Icon), colors.0, 1);
            theme::text_in(ui, inside.with_min_x(inside.left() + 32.0), Align2::LEFT_CENTER, title, font(14.0, Weight::Regular), colors.1, 1);
            ui.add_space(4.0);
            if response.clicked() {
                self.open_page(page);
            }
        }

        let panel = ui.max_rect().with_min_y(ui.max_rect().bottom() - 262.0);
        ui.painter().rect_filled(panel, 14.0, theme::PANEL);
        child(ui, panel.shrink(16.0), |ui| self.live_panel(ui));
    }

    fn live_panel(&mut self, ui: &mut Ui) {
        let (voice, running) = {
            let state = self.core.state();
            (state.voice.map_or("Réglage perso", |v| VOICES[v].name), state.running.is_some())
        };
        theme::label(ui, "VOIX ACTUELLE", 10.5, Weight::Semibold, MUTED);
        ui.add_space(2.0);
        ui.add(Label::new(RichText::new(voice).font(font(17.0, Weight::Bold))).truncate());
        ui.add_space(12.0);
        if theme::switch(ui, "Effets activés", self.core.bank.enabled()) {
            self.core.toggle_effects();
        }
        ui.add_space(10.0);
        if theme::switch(ui, "Couper le micro", self.core.live.muted()) {
            self.core.toggle_mute();
        }

        let (input, output) = self.core.live.take_peaks();
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        for (level, peak) in self.meters.iter_mut().zip([input, output]) {
            // Peaks on a 60 dB scale, rising at once and falling gently.
            let target = if peak > 0.0 { ((20.0 * peak.log10() + 60.0) / 60.0).clamp(0.0, 1.0) } else { 0.0 };
            *level = if target > *level { target } else { *level + (target - *level) * (1.0 - 0.85f32.powf(dt / 0.03)) };
        }
        if !running && self.meters.iter().any(|m| *m > 0.005) {
            ui.ctx().request_repaint();
        }
        for (name, level, space) in [("Micro", self.meters[0], 14.0), ("Voix forgée", self.meters[1], 8.0)] {
            ui.add_space(space);
            theme::label(ui, name, 11.0, Weight::Regular, MUTED);
            ui.add_space(5.0);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
            theme::meter(ui.painter(), rect, level, Fill::Meter);
        }

        ui.add_space(16.0);
        let (glyph, text) = if running { (icon::STOP, "Arrêter") } else { (icon::PLAY, "Démarrer") };
        if button(glyph, text).primary().large().min_width(ui.available_width()).show(ui) {
            self.core.toggle_engine();
        }
    }

    fn page_header(&self, ui: &mut Ui) {
        let (_, _, _, title, subtitle) = PAGES.into_iter().find(|p| p.0 == self.page).unwrap_or(PAGES[0]);
        let (text, mood, since, live) = {
            let state = self.core.state();
            (state.status.text.clone(), state.status.mood, state.status.since, state.running.is_some())
        };
        let area = ui.max_rect();
        theme::label(ui, title, 26.0, Weight::Bold, TEXT);
        theme::label(ui, subtitle, 13.0, Weight::Regular, MUTED);

        // Status pill; it lights up again whenever it says something new.
        let galley = theme::layout(ui.ctx(), &text, font(13.0, Weight::Regular), TEXT, 440.0f32.min(area.width() - 300.0), 1);
        let size = vec2(galley.size().x + 47.0, 32.0);
        let pill = Rect::from_min_size(pos2(area.right() - size.x, area.center().y - 16.0), size);
        let fresh = (since.elapsed().as_secs_f32() / 0.26).min(1.0);
        if fresh < 1.0 {
            ui.ctx().request_repaint();
        }
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(0.35 + 0.65 * fresh);
        painter.rect_filled(pill, 16.0, theme::PANEL);
        let dot = pos2(pill.left() + 19.0, pill.center().y);
        if live {
            // A soft ring pulses while the voice is live.
            let t = (ui.input(|i| i.time) / 1.6).fract() as f32;
            let grow = emath::easing::cubic_out(t);
            painter.circle_filled(dot, 5.0 * (1.0 + 1.6 * grow), theme::OK.gamma_multiply(0.55 * (1.0 - t)));
        }
        let color = match mood {
            Mood::Neutral => MUTED,
            Mood::Good => theme::OK,
            Mood::Warning => theme::WARN,
        };
        painter.circle_filled(dot, 5.0, color);
        let cut = galley.elided;
        painter.galley(pos2(pill.left() + 33.0, pill.center().y - galley.size().y / 2.0), galley, TEXT);
        let response = ui.interact(pill, Id::unique("status"), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));
        if cut {
            response.on_hover_text(text);
        }
    }

    /// Draws a list, sliding it in again when `key` changes.
    fn list(&mut self, ui: &mut Ui, key: String, content: impl FnOnce(&mut Self, &mut Ui)) {
        if self.list.0 != key {
            self.list = (key, Instant::now());
        }
        let (rect, since) = (ui.available_rect_before_wrap(), self.list.1);
        slide_in(ui, rect, since, |ui| content(self, ui));
    }

    // ---------------------------------------------------------------- voices

    fn voices(&mut self, ui: &mut Ui) {
        let (current, hotkeys, bring) = {
            let mut state = self.core.state();
            let hotkeys: Vec<String> = (0..VOICES.len()).map(|v| state.hotkey_text(&voice_target(v))).collect();
            (state.voice, hotkeys, std::mem::take(&mut state.show_voice))
        };
        if let Some(voice) = current.filter(|_| bring) {
            self.category = self.category.filter(|c| *c == VOICES[voice].category);
        }
        let mut categories: Vec<(&'static str, usize)> = Vec::new();
        for voice in VOICES {
            match categories.last_mut() {
                Some(last) if last.0 == voice.category => last.1 += 1,
                _ => categories.push((voice.category, 1)),
            }
        }

        scroll(ui, "voices", |ui| {
            ui.horizontal_top(|ui| {
                let chips = vec2(ui.available_width() - 150.0, 0.0);
                ui.allocate_ui_with_layout(chips, Layout::top_down(Align::Min), |ui| {
                    ui.set_min_width(chips.x);
                    wrap(ui, 8.0, |ui| {
                        if theme::chip(ui, "Toutes", Some(VOICES.len()), self.category.is_none()) {
                            self.category = None;
                        }
                        for (name, count) in &categories {
                            if theme::chip(ui, name, Some(*count), self.category == Some(name)) {
                                self.category = Some(name);
                            }
                        }
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if button("", "Voix naturelle").tip("Coupe tous les effets").show(ui) {
                        self.core.clear_effects();
                    }
                });
            });
            for (name, count) in categories.iter().filter(|c| self.category.is_none_or(|k| k == c.0)) {
                ui.add_space(18.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(*name).font(font(16.0, Weight::Semibold)));
                    ui.add_space(10.0);
                    Frame::new().fill(theme::PANEL2).corner_radius(9).inner_margin(Margin::symmetric(8, 1)).show(ui, |ui| {
                        ui.label(RichText::new(count.to_string()).size(11.5).color(MUTED));
                    });
                });
                ui.add_space(12.0);
                wrap(ui, 12.0, |ui| {
                    for (i, voice) in VOICES.iter().enumerate().filter(|(_, v)| v.category == *name) {
                        let (rect, response) = theme::tile(ui, voice.name, vec2(172.0, 88.0), current == Some(i));
                        if bring && current == Some(i) {
                            response.scroll_to_me(None);
                        }
                        let inside = rect.shrink2(vec2(14.0, 11.0));
                        let title = theme::text_in(ui, inside, Align2::LEFT_TOP, voice.name, font(15.0, Weight::Semibold), TEXT, 1);
                        let below = inside.with_min_y(title.bottom() + 2.0);
                        // The hotkey takes the place of the second line.
                        let rows = if hotkeys[i].is_empty() { 2 } else { 1 };
                        theme::text_in(ui, below, Align2::LEFT_TOP, voice.description, font(11.5, Weight::Regular), MUTED, rows);
                        theme::text_in(ui, inside, Align2::LEFT_BOTTOM, &hotkeys[i], font(10.5, Weight::Regular), ACCENT, 1);
                        if response.clicked() {
                            self.core.select_voice(i);
                        }
                        theme::menu(&response, |ui| self.hotkey_menu(ui, &voice_target(i), &format!("Voix {}", voice.name)));
                    }
                });
            }
            ui.add_space(14.0);
            theme::hint(ui, "Clic droit sur une voix pour lui donner un raccourci clavier. Affine ensuite le rendu dans Effets.");
            ui.add_space(24.0);
        });
    }

    fn hotkey_menu(&self, ui: &mut Ui, target: &str, label: &str) {
        if theme::menu_item(ui, "Assigner un raccourci…", TEXT) {
            self.core.edit_hotkey(target.into(), label.into());
        }
        if theme::menu_item(ui, "Retirer le raccourci", TEXT) {
            self.core.clear_hotkey(target);
        }
    }

    // ---------------------------------------------------------------- effects

    fn effects(&mut self, ui: &mut Ui) {
        const WIDTH: f32 = 270.0;
        const GAP: f32 = 14.0;
        let bank = self.core.bank.clone();
        scroll(ui, "effects", |ui| {
            let help = "Une voix règle ces effets pour toi. Ajuste-les ou combine-en autant que tu veux : ça s'entend tout de suite.";
            both_ends(ui, 36.0, |ui| theme::hint(ui, help), |ui| {
                if button("", "Tout désactiver").show(ui) {
                    self.core.clear_effects();
                }
            });
            ui.add_space(14.0);
            let columns = (((ui.available_width() + GAP) / (WIDTH + GAP)) as usize).max(1);
            for line in bank.all.chunks(columns) {
                // Cards of a line share the height of the tallest.
                let note = |text: &str| theme::layout(ui.ctx(), text, font(11.5, Weight::Regular), MUTED, WIDTH - 36.0, 4);
                let notes: Vec<_> = line.iter().map(|e| note(e.description)).collect();
                let height = |i: usize| 16.0 + 22.0 + 6.0 + notes[i].size().y + 8.0 + line[i].params.len() as f32 * 48.0 + 14.0;
                let height = (0..line.len()).map(height).fold(0.0, f32::max);
                let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                ui.add_space(GAP);
                if !ui.is_rect_visible(area) {
                    continue;
                }
                for (i, (effect, note)) in line.iter().zip(notes).enumerate() {
                    let rect = Rect::from_min_size(area.min + vec2(i as f32 * (WIDTH + GAP), 0.0), vec2(WIDTH, height));
                    let on = ui.ctx().animate_bool_with_time(Id::unique(("effect", effect.id)), effect.enabled(), 0.25);
                    theme::surface(ui.painter(), rect, 14.0, on);
                    let inside = rect.shrink2(vec2(18.0, 16.0));
                    child(ui, inside, |ui| {
                        ui.push_id(effect.id, |ui| {
                            both_ends(
                                ui,
                                22.0,
                                |ui| _ = ui.label(RichText::new(effect.name).font(font(15.0, Weight::Semibold))),
                                |ui| {
                                    if theme::switch(ui, "", effect.enabled()) {
                                        effect.set_enabled(!effect.enabled());
                                    }
                                },
                            );
                            ui.add_space(6.0);
                            let (place, _) = ui.allocate_exact_size(note.size(), Sense::hover());
                            ui.painter().galley(place.min, note, MUTED);
                            ui.add_space(8.0);
                            ui.multiply_opacity(0.4 + 0.6 * on);
                            for param in &effect.params {
                                ui.add_space(5.0);
                                both_ends(
                                    ui,
                                    18.0,
                                    |ui| _ = ui.label(RichText::new(param.label).size(12.0).color(MUTED)),
                                    |ui| _ = ui.label(RichText::new(param.display()).size(12.0)),
                                );
                                ui.add_space(3.0);
                                if let Some(value) = theme::slider(ui, param.label, WIDTH - 36.0, (param.min, param.max), param.get()) {
                                    param.set(value);
                                }
                            }
                        });
                    });
                }
            }
            ui.add_space(10.0);
        });
    }

    // ---------------------------------------------------------------- soundboards

    fn soundboards(&mut self, ui: &mut Ui) {
        let area = ui.max_rect().with_max_y(ui.max_rect().bottom() - 20.0);
        let side = area.with_max_x(area.left() + 214.0);
        ui.painter().rect_filled(side, 14.0, theme::PANEL);
        child(ui, side.shrink2(vec2(12.0, 14.0)), |ui| self.board_list(ui));
        child(ui, area.with_min_x(side.right() + 16.0), |ui| self.pads(ui));

        let (hovering, dropped) = ui.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.clone()));
        if hovering {
            let mine = self.core.state().current_board().is_some_and(|b| !b.is_built_in());
            ui.painter().rect_filled(area, 14.0, Color32::from_black_alpha(170));
            ui.painter().rect_stroke(area, 14.0, Stroke::new(2.0, ACCENT), StrokeKind::Inside);
            let text = if mine { "Dépose tes sons ici" } else { "Choisis d'abord une de tes soundboards" };
            theme::text_in(ui, area, Align2::CENTER_CENTER, text, font(19.0, Weight::Semibold), TEXT, 1);
        }
        let paths: Vec<_> = dropped.iter().map(|f| f.path().to_path_buf()).collect();
        if !paths.is_empty() {
            self.core.drop_files(paths);
        }
    }

    fn board_list(&mut self, ui: &mut Ui) {
        let (boards, current) = {
            let state = self.core.state();
            let boards: Vec<(u64, String, usize)> = state.boards.iter().map(|b| (b.id, b.name.clone(), b.clips.len())).collect();
            (boards, state.board)
        };
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            theme::section(ui, "Mes soundboards");
        });
        ui.add_space(10.0);
        let rest = ui.available_rect_before_wrap();
        child(ui, rest.with_max_y(rest.bottom() - 92.0), |ui| {
            scroll(ui, "boards", |ui| {
                for (id, name, count) in boards {
                    let (rect, response) = theme::row(ui, &name, 40.0, id == current);
                    let inside = rect.shrink2(vec2(14.0, 0.0));
                    let color = if id == current { TEXT } else { MUTED };
                    let number = theme::text_in(ui, inside, Align2::RIGHT_CENTER, &count.to_string(), font(13.0, Weight::Regular), MUTED, 1);
                    let left = inside.with_max_x(number.left() - 8.0);
                    theme::text_in(ui, left, Align2::LEFT_CENTER, &name, font(13.0, Weight::Semibold), color, 1);
                    ui.add_space(4.0);
                    if response.clicked() {
                        self.core.select_board(id);
                    }
                }
            });
        });
        child(ui, rest.with_min_y(rest.bottom() - 82.0), |ui| {
            if button(icon::PLUS, "Nouvelle soundboard").left().min_width(ui.available_width()).show(ui) {
                self.core.new_board();
            }
            ui.add_space(8.0);
            if button(icon::FOLDER, "Importer un dossier").left().min_width(ui.available_width()).show(ui) {
                self.core.import_folder();
            }
        });
    }

    fn pads(&mut self, ui: &mut Ui) {
        let (board, name, mine, clips, download, busy, live) = {
            let state = self.core.state();
            let Some(board) = state.current_board() else { return };
            let clips: Vec<(Arc<Clip>, String)> = board.clips.iter().map(|c| (c.clone(), state.hotkey_text(&pad_target(c)))).collect();
            let download = state.download.as_ref().map(|d| (d.text.clone(), d.progress));
            let busy = state.download.is_some() || state.installing_tool;
            (board.id, board.name.clone(), !board.is_built_in(), clips, download, busy, state.running.is_some())
        };
        let playing = if live { self.core.sounds.state() } else { PlayState::Silent };
        let progress = if live { self.core.sounds.progress() } else { Vec::new() };

        let wide = ui.available_width() > 560.0;
        both_ends(
            ui,
            36.0,
            |ui| {
                let max = ui.available_width() - if mine { 78.0 } else { 0.0 };
                let title = theme::layout(ui.ctx(), &name, font(19.0, Weight::Semibold), TEXT, max.max(40.0), 1);
                ui.label(title);
                if mine {
                    ui.add_space(10.0);
                    if button(icon::PEN, "").ghost().tip("Renommer").show(ui) {
                        self.core.rename_board();
                    }
                    if button(icon::BIN, "").ghost().tip("Supprimer la soundboard").show(ui) {
                        self.core.delete_board();
                    }
                }
            },
            |ui| {
                if button(icon::STOP, "Stop").tip("Arrêter tous les sons").show(ui) {
                    self.core.sounds.stop_all();
                }
                ui.add_space(8.0);
                let paused = playing == PlayState::Paused;
                let (glyph, text) = if paused { (icon::PLAY, "Reprendre") } else { (icon::PAUSE, "Pause") };
                let tip = "Mettre en pause ou reprendre les sons en cours (un clic sur un son le met aussi en pause)";
                if button(glyph, text).enabled(playing != PlayState::Silent).tip(tip).show(ui) {
                    self.core.toggle_pause_sounds();
                }
                ui.add_space(14.0);
                let volume = self.core.sounds.volume() as f64;
                if let Some(volume) = theme::slider(ui, "Volume des sons", if wide { 110.0 } else { 70.0 }, (0.0, 1.5), volume) {
                    self.core.sounds.set_volume(volume as f32);
                }
                ui.add_space(8.0);
                ui.label(RichText::new(icon::VOLUME).font(font(14.0, Weight::Icon)).color(MUTED)).on_hover_text("Volume des sons");
            },
        );
        ui.add_space(12.0);
        if mine {
            ui.horizontal(|ui| {
                if button(icon::PLUS, "Ajouter des sons").primary().show(ui) {
                    self.core.add_sounds();
                }
                ui.add_space(10.0);
                if button(icon::LINK, "Ajouter depuis un lien").enabled(!busy).show(ui) {
                    self.core.add_link();
                }
            });
            ui.add_space(14.0);
        }
        if let Some((text, progress)) = download {
            let (panel, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
            ui.painter().rect_filled(panel, 12.0, theme::PANEL);
            let inside = panel.shrink2(vec2(14.0, 10.0));
            let bar = Rect::from_min_max(pos2(inside.left(), inside.bottom() - 7.0), pos2(inside.right() - 100.0, inside.bottom() - 1.0));
            theme::text_in(ui, inside.with_max_x(bar.right()), Align2::LEFT_TOP, &text, font(13.0, Weight::Regular), TEXT, 1);
            theme::meter(ui.painter(), bar, progress, Fill::Ember);
            child(ui, inside.with_min_x(inside.right() - 84.0), |ui| {
                if button("", "Annuler").small().min_width(84.0).show(ui) {
                    self.core.cancel_download();
                }
            });
            ui.add_space(14.0);
        }

        let help = if mine {
            "Glisse-dépose des fichiers ici, ajoute des sons ou colle un lien. Clic sur un son qui joue pour le mettre en pause. Clic droit : arrêter, raccourci ou retirer."
        } else {
            "Soundboard fournie avec VoxForge (sons créés par l'app). Crée ta propre soundboard pour ajouter tes sons et musiques."
        };
        let rest = ui.available_rect_before_wrap();
        child(ui, rest.with_min_y(rest.bottom() - 36.0), |ui| theme::hint(ui, help));
        child(ui, rest.with_max_y(rest.bottom() - 46.0), |ui| {
            self.list(ui, format!("board {board}"), |app, ui| {
                scroll(ui, &format!("pads {board}"), |ui| {
                    wrap(ui, 12.0, |ui| {
                        for (clip, hotkey) in &clips {
                            let state = progress.iter().find(|p| p.0 == clip.id).map(|p| (p.1, p.2));
                            app.pad(ui, clip, hotkey, state, mine);
                        }
                    });
                });
            });
        });
    }

    /// `playing` is the progress, and whether it is paused.
    fn pad(&self, ui: &mut Ui, clip: &Arc<Clip>, hotkey: &str, playing: Option<(f32, bool)>, mine: bool) {
        let (rect, response) = theme::tile(ui, &clip.name, vec2(150.0, 84.0), playing.is_some());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let inside = rect.shrink2(vec2(13.0, 11.0));
        // Room for the pause icon.
        let paused = playing.is_some_and(|p| p.1);
        let title = inside.with_max_x(inside.right() - if paused { 18.0 } else { 0.0 });
        theme::text_in(ui, title, Align2::LEFT_TOP, &clip.name, font(13.0, Weight::Semibold), TEXT, 2);
        let bottom = inside.with_max_y(inside.bottom() - if playing.is_some() { 6.0 } else { 0.0 });
        theme::text_in(ui, bottom, Align2::LEFT_BOTTOM, hotkey, font(10.5, Weight::Regular), ACCENT, 1);
        if let Some((progress, _)) = playing {
            let bar = inside.with_min_y(inside.bottom() - 3.0);
            theme::meter(ui.painter(), bar, progress, Fill::Ember);
            if paused {
                theme::text_in(ui, inside, Align2::RIGHT_TOP, icon::PAUSE, font(13.0, Weight::Icon), ACCENT, 1);
            }
        }
        if response.clicked() {
            self.core.play(clip.clone());
        }
        theme::menu(&response, |ui| {
            if theme::menu_item(ui, "Arrêter ce son", TEXT) {
                self.core.sounds.stop(clip.id);
            }
            theme::menu_line(ui);
            self.hotkey_menu(ui, &pad_target(clip), &format!("Son {}", clip.name));
            if mine {
                theme::menu_line(ui);
                if theme::menu_item(ui, "Retirer ce son", TEXT) {
                    self.core.remove_clip(clip.clone());
                }
            }
        });
        response.on_hover_text(&clip.name);
    }

    // ---------------------------------------------------------------- sources

    fn search(&mut self, ui: &Ui, site: crate::sources::Site) {
        let query = self.search.trim().to_string();
        if query.chars().count() < 2 {
            self.core.warn_short_search();
            ui.memory_mut(|m| m.request_focus(Id::unique("search")));
        } else {
            self.core.browse(Request::Search(site, query));
        }
    }

    fn sources(&mut self, ui: &mut Ui) {
        if !std::mem::replace(&mut self.sources_opened, true) {
            self.core.browse(Request::Shelf(SITES[0].site, SITES[0].shelves[0].0));
        }
        let site = self.core.state().sources.site;
        let area = ui.max_rect().with_max_y(ui.max_rect().bottom() - 20.0);
        let side = area.with_max_x(area.left() + 214.0);
        ui.painter().rect_filled(side, 14.0, theme::PANEL);
        child(ui, side.shrink2(vec2(12.0, 14.0)), |ui| {
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                theme::section(ui, "Sites");
            });
            ui.add_space(10.0);
            for info in &SITES {
                let width = ui.available_width() - 28.0;
                let note = theme::layout(ui.ctx(), info.description, font(11.5, Weight::Regular), MUTED, width, 6);
                let (rect, response) = theme::row(ui, info.name, 38.0 + note.size().y, info.site == site);
                let inside = rect.shrink2(vec2(14.0, 8.0));
                let color = if info.site == site { TEXT } else { MUTED };
                theme::text_in(ui, inside, Align2::LEFT_TOP, info.name, font(13.0, Weight::Semibold), color, 1);
                ui.painter().galley(inside.left_bottom() - vec2(0.0, note.size().y), note, MUTED);
                ui.add_space(4.0);
                if response.clicked() && info.site != site {
                    // A typed search is kept when switching site.
                    if self.search.trim().chars().count() >= 2 {
                        self.search(ui, info.site);
                    } else {
                        self.core.browse(Request::Shelf(info.site, info.shelves[0].0));
                    }
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                theme::hint(ui, "Les sons appartiennent à leurs auteurs : télécharge-les pour ton usage perso.");
            });
        });
        child(ui, area.with_min_x(side.right() + 16.0), |ui| self.results(ui, site));
    }

    fn results(&mut self, ui: &mut Ui, site: crate::sources::Site) {
        let (listing, in_board, loading, previewing, adding_all, scroll_to, boards, target) = {
            let mut state = self.core.state();
            let boards: Vec<(u64, String)> = state.boards.iter().filter(|b| !b.is_built_in()).map(|b| (b.id, b.name.clone())).collect();
            let target = state.target().map(|b| b.name.clone()).unwrap_or_default();
            let sources = &mut state.sources;
            let shown = (sources.listing.clone(), sources.before_board.is_some(), sources.loading, sources.previewing.clone());
            (shown.0, shown.1, shown.2, shown.3, sources.adding_all, sources.scroll_to.take(), boards, target)
        };

        ui.horizontal(|ui| {
            let width = (ui.available_width() - 130.0 - 278.0).max(140.0);
            let placeholder = "Rechercher un son ou une musique (ex. bruh, vine boom, daft punk…)";
            let typed = theme::input(ui, Id::unique("search"), width, icon::SEARCH, placeholder, &mut self.search);
            let entered = typed.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(10.0);
            if button(icon::SEARCH, "Rechercher").primary().show(ui) || entered {
                self.search(ui, site);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let names: Vec<&str> = boards.iter().map(|b| b.1.as_str()).collect();
                if let Some(chosen) = theme::choice(ui, "target", 170.0, &target, &names) {
                    self.core.state().target_board = Some(boards[chosen].0);
                }
                ui.add_space(10.0);
                ui.label(RichText::new("Ajouter dans").color(MUTED));
            });
        });
        ui.add_space(12.0);
        wrap(ui, 8.0, |ui| {
            let shelves = SITES.iter().find(|s| s.site == site).map_or(&[][..], |s| s.shelves);
            for (key, name) in shelves {
                let request = Request::Shelf(site, key);
                if theme::chip(ui, name, None, listing.request.as_ref() == Some(&request)) {
                    self.search.clear();
                    self.core.browse(request);
                }
            }
        });
        ui.add_space(14.0);

        let opened = matches!(listing.request, Some(Request::Board(_)));
        both_ends(
            ui,
            38.0,
            |ui| {
                if in_board && button(icon::BACK, "").ghost().tip("Revenir aux résultats").show(ui) {
                    self.core.back_from_board();
                }
                ui.vertical(|ui| {
                    let width = ui.available_width();
                    let title = theme::layout(ui.ctx(), &listing.title, font(15.0, Weight::Semibold), TEXT, width, 1);
                    ui.label(title);
                    let note = theme::layout(ui.ctx(), &listing.hint, font(11.5, Weight::Regular), MUTED, width, 1);
                    ui.label(note);
                });
            },
            |ui| {
                if !listing.sounds.is_empty() {
                    let text = match adding_all {
                        Some((done, total)) => format!("Ajout… {done}/{total}"),
                        None if opened => "Importer toute la soundboard".into(),
                        None => "Tout ajouter".into(),
                    };
                    let enabled = adding_all.is_none() && listing.sounds.iter().any(can_add);
                    if button(icon::DOWNLOAD, &text).enabled(enabled).show(ui) {
                        self.core.add_all_remote();
                    }
                }
            },
        );
        ui.add_space(10.0);

        if let Some(text) = &listing.empty {
            let area = ui.available_rect_before_wrap();
            let middle = Rect::from_center_size(area.center(), vec2(area.width().min(420.0), area.height()));
            theme::text_in(ui, middle, Align2::CENTER_CENTER, text, font(13.0, Weight::Regular), MUTED, 6);
            return;
        }
        if loading && listing.sounds.is_empty() && listing.boards.is_empty() {
            let center = ui.available_rect_before_wrap().center();
            ui.put(Rect::from_center_size(center, Vec2::splat(30.0)), Spinner::new().size(26.0).color(ACCENT));
            return;
        }
        let key = format!("sources {:?}", listing.request);
        self.list(ui, key, |app, ui| {
            let mut opening = None;
            let offset = scroll_from(ui, "results", scroll_to, |ui| {
                wrap(ui, 12.0, |ui| {
                    for board in &listing.boards {
                        let (rect, response) = theme::tile(ui, &board.name, vec2(190.0, 64.0), false);
                        if ui.is_rect_visible(rect) {
                            let inside = rect.shrink2(vec2(14.0, 10.0));
                            theme::text_in(ui, inside, Align2::LEFT_CENTER, icon::SOUNDS, font(16.0, Weight::Icon), ACCENT, 1);
                            let text = inside.with_min_x(inside.left() + 28.0);
                            theme::text_in(ui, text, Align2::LEFT_CENTER, &board.name, font(13.0, Weight::Semibold), TEXT, 2);
                        }
                        if response.on_hover_text("Voir les sons de cette soundboard").clicked() {
                            opening = Some(board.clone());
                        }
                    }
                });
                if !listing.boards.is_empty() {
                    ui.add_space(12.0);
                }
                for item in &listing.sounds {
                    app.remote_sound(ui, item, previewing.as_deref() == Some(&item.sound.url));
                }
                if listing.has_more {
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| {
                        if button("", if loading { "Chargement…" } else { "Plus de résultats" }).enabled(!loading).show(ui) {
                            app.core.more_results();
                        }
                    });
                }
                ui.add_space(8.0);
            });
            if let Some(board) = opening {
                app.core.open_remote_board(board, offset);
            }
        });
    }

    fn remote_sound(&self, ui: &mut Ui, item: &crate::core::RemoteItem, previewing: bool) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        ui.add_space(6.0);
        if !ui.is_rect_visible(rect) {
            return;
        }
        let sound = &item.sound;
        ui.painter().rect_filled(rect, 10.0, theme::PANEL);
        child(ui, rect.shrink2(vec2(8.0, 0.0)), |ui| {
            ui.push_id(&sound.url, |ui| {
                both_ends(
                    ui,
                    46.0,
                    |ui| {
                        let glyph = if previewing { icon::STOP } else { icon::PLAY };
                        if button(glyph, "").ghost().tip("Écouter dans ton casque").show(ui) {
                            self.core.toggle_preview(sound.clone());
                        }
                        ui.add_space(10.0);
                        let place = ui.available_rect_before_wrap();
                        let name = font(13.0, Weight::Regular);
                        match &sound.details {
                            Some(details) => {
                                let (top, bottom) = (place.with_max_y(place.center().y + 1.0), place.with_min_y(place.center().y + 1.0));
                                theme::text_in(ui, top, Align2::LEFT_BOTTOM, &sound.name, name, TEXT, 1);
                                theme::text_in(ui, bottom, Align2::LEFT_TOP, details, font(11.5, Weight::Regular), MUTED, 1);
                            }
                            None => _ = theme::text_in(ui, place, Align2::LEFT_CENTER, &sound.name, name, TEXT, 1),
                        }
                    },
                    |ui| {
                        let (glyph, color) = match item.adding {
                            Adding::No => (icon::PLUS, ACCENT),
                            Adding::Running => (icon::WAITING, ACCENT),
                            Adding::Done => (icon::CHECK, theme::OK),
                            Adding::Failed => (icon::FAILED, theme::WARN),
                        };
                        let tip = "Ajouter à la soundboard choisie";
                        if button(glyph, "").ghost().color(color).enabled(can_add(item)).tip(tip).show(ui) {
                            self.core.add_remote(sound.clone());
                        }
                        ui.add_space(12.0);
                        ui.label(RichText::new(sound.duration_text()).size(11.5).color(MUTED));
                    },
                );
            });
        });
    }

    // ---------------------------------------------------------------- settings

    fn settings(&mut self, ui: &mut Ui) {
        scroll(ui, "settings", |ui| {
            let width = (ui.available_width() - 16.0) / 2.0;
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(width);
                    theme::card(ui, |ui| self.device_card(ui));
                    theme::card(ui, |ui| self.cable_card(ui));
                });
                ui.add_space(16.0);
                ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(width);
                    theme::card(ui, |ui| self.hotkey_card(ui));
                    theme::card(ui, |ui| self.window_card(ui));
                    theme::card(ui, |ui| self.update_card(ui));
                });
            });
        });
    }

    fn device_card(&self, ui: &mut Ui) {
        let (inputs, outputs, mic, output, monitor, monitoring) = {
            let state = self.core.state();
            let name = |d: Option<&crate::audio::devices::Device>| d.map_or("(Aucune)".to_string(), |d| d.name.clone());
            let chosen = (name(state.mic()), name(state.output()), name(state.monitor()));
            (state.inputs.clone(), state.outputs.clone(), chosen.0, chosen.1, chosen.2, state.settings.monitor_enabled)
        };
        let width = ui.available_width();
        both_ends(ui, 28.0, |ui| theme::section(ui, "Appareils"), |ui| {
            if button(icon::REFRESH, "Actualiser").ghost().tip("Actualiser la liste").show(ui) {
                self.core.refresh_devices();
            }
        });
        ui.add_space(8.0);
        let label = |ui: &mut Ui, text: &str| {
            theme::label(ui, text, 12.0, Weight::Regular, MUTED);
            ui.add_space(5.0);
        };
        label(ui, "Microphone");
        let names: Vec<&str> = inputs.iter().map(|d| d.name.as_str()).collect();
        if let Some(i) = theme::choice(ui, "mic", width, &mic, &names) {
            self.core.change_devices(|s| s.mic_id = Some(inputs[i].id.clone()));
        }
        ui.add_space(14.0);
        let gain = self.core.live.input_gain() as f64;
        both_ends(
            ui,
            18.0,
            |ui| _ = ui.label(RichText::new("Gain du micro").size(12.0).color(MUTED)),
            |ui| _ = ui.label(RichText::new(format!("{:.0} %", gain * 100.0)).size(12.0).color(MUTED)),
        );
        ui.add_space(4.0);
        if let Some(gain) = theme::slider(ui, "Gain du micro", width, (0.0, 3.0), gain) {
            self.core.live.set_input_gain(gain as f32);
        }
        ui.add_space(16.0);
        label(ui, "Sortie vers Discord / jeux / OBS");
        let devices: Vec<&str> = outputs.iter().map(|d| d.name.as_str()).collect();
        let names: Vec<&str> = std::iter::once("(Aucune)").chain(devices.iter().copied()).collect();
        if let Some(i) = theme::choice(ui, "output", width, &output, &names) {
            let id = i.checked_sub(1).map_or(String::new(), |i| outputs[i].id.clone());
            self.core.change_devices(|s| s.output_id = Some(id));
        }
        ui.add_space(20.0);
        if theme::switch(ui, "M'écouter dans le casque", monitoring) {
            self.core.change_devices(|s| s.monitor_enabled = !monitoring);
        }
        ui.add_space(10.0);
        if let Some(i) = theme::choice(ui, "monitor", width, &monitor, &devices) {
            self.core.change_devices(|s| s.monitor_id = Some(outputs[i].id.clone()));
        }
        ui.add_space(6.0);
        theme::hint(ui, "Utilise un casque : avec des haut-parleurs, le micro réentend sa propre voix et ça siffle.");
    }

    fn cable_card(&self, ui: &mut Ui) {
        let (present, work) = {
            let state = self.core.state();
            (state.cable().is_some(), state.cable_work.clone())
        };
        theme::section(ui, "Câble virtuel");
        ui.add_space(12.0);
        Frame::new().fill(theme::PANEL2).corner_radius(10).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (glyph, color, text) = if present {
                (icon::CHECK, theme::OK, "Câble détecté. Sortie : « CABLE Input ». Dans Discord / OBS, choisis le micro « CABLE Output ».")
            } else {
                (
                    icon::WARNING,
                    theme::WARN,
                    "Câble non installé : Discord, OBS et tes jeux ne peuvent pas encore entendre ta voix forgée. En attendant, active « M'écouter » pour tester.",
                )
            };
            let galley = theme::layout(ui.ctx(), text, font(13.0, Weight::Regular), TEXT, ui.available_width() - 28.0, 8);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y), Sense::hover());
            theme::text_in(ui, rect, Align2::LEFT_CENTER, glyph, font(16.0, Weight::Icon), color, 1);
            ui.painter().galley(rect.min + vec2(28.0, 0.0), galley, TEXT);
        });
        ui.add_space(10.0);
        theme::hint(ui, "Le câble virtuel (VB-Cable, gratuit) crée un faux micro « CABLE Output ». VoxForge joue ta voix forgée dedans, et Discord, OBS ou ton jeu l'écoutent comme un vrai micro.");
        if !present {
            ui.add_space(12.0);
            let text = work.as_deref().unwrap_or("Installer le câble virtuel");
            if button(icon::DOWNLOAD, text).primary().enabled(work.is_none()).show(ui) {
                self.core.install_cable();
            }
            ui.add_space(8.0);
            theme::hint(ui, "VoxForge télécharge l'installeur officiel de vb-audio.com et le lance. Windows te demande l'autorisation : clique Oui, puis « Install Driver ». Redémarre ensuite le PC.");
        }
    }

    fn hotkey_card(&self, ui: &mut Ui) {
        theme::section(ui, "Raccourcis");
        ui.add_space(4.0);
        theme::hint(ui, "Ils marchent partout, même en jeu. Clic droit sur une voix ou un son pour lui en donner un.");
        ui.add_space(12.0);
        let texts = ACTIONS.map(|(target, _)| self.core.state().hotkey_text(target));
        for ((target, label), text) in ACTIONS.into_iter().zip(texts) {
            ui.push_id(target, |ui| {
                both_ends(ui, 32.0, |ui| _ = ui.label(label), |ui| {
                    let text = if text.is_empty() { "Aucun" } else { &text };
                    if button("", text).small().min_width(130.0).tip("Clique pour changer").show(ui) {
                        self.core.edit_hotkey(target.into(), label.into());
                    }
                });
            });
            ui.add_space(6.0);
        }
    }

    fn window_card(&self, ui: &mut Ui) {
        let on = self.core.state().settings.close_to_tray;
        theme::section(ui, "Fenêtre");
        ui.add_space(12.0);
        if theme::switch(ui, "Fermer = rester en arrière-plan", on) {
            self.core.state().settings.close_to_tray = !on;
        }
        ui.add_space(10.0);
        theme::hint(ui, "La croix cache VoxForge dans la zone de notification (flèche en bas à droite) : ta voix continue. Clic droit sur l'icône pour quitter.");
    }

    fn update_card(&self, ui: &mut Ui) {
        let (on, text, busy) = {
            let state = self.core.state();
            (state.settings.auto_update, state.update_text.clone(), state.checking_update || state.ready_update.is_some())
        };
        theme::section(ui, "Mises à jour");
        ui.add_space(12.0);
        if theme::switch(ui, "Mises à jour automatiques", on) {
            self.core.set_auto_update(!on);
        }
        ui.add_space(10.0);
        theme::hint(ui, "VoxForge cherche les nouvelles versions au démarrage puis toutes les 6 heures, les télécharge en arrière-plan et les installe quand tu quittes l'appli (ou tout de suite avec le bouton en haut).");
        ui.add_space(12.0);
        both_ends(ui, 36.0, |ui| _ = theme::label(ui, text, 13.0, Weight::Regular, MUTED), |ui| {
            if button("", "Rechercher").small().enabled(!busy).show(ui) {
                self.core.run(|c| c.check_update(true));
            }
        });
    }

    // ---------------------------------------------------------------- dialogs

    fn dialogs(&mut self, ctx: &Context) {
        let Some(dialog) = self.core.state().dialogs.first().cloned() else { return };
        let fresh = self.dialog.id != dialog.id;
        if fresh {
            self.dialog = DialogInput { id: dialog.id, ..Default::default() };
            if let DialogKind::Text { value, .. } = &dialog.kind {
                self.dialog.text = value.clone();
            }
        }
        let frame = Frame::new()
            .fill(theme::PANEL)
            .stroke(Stroke::new(1.0, theme::LINE))
            .corner_radius(14)
            .shadow(epaint::Shadow { offset: [0, 6], blur: 28, spread: 0, color: Color32::from_black_alpha(140) })
            .inner_margin(Margin { left: 22, right: 22, top: 18, bottom: 20 });
        let mut answer = None;
        Modal::new(Id::unique(("dialog", dialog.id))).frame(frame).backdrop_color(Color32::from_black_alpha(150)).show(ctx, |ui| {
            ui.set_width(410.0);
            theme::section(ui, &dialog.title);
            ui.add_space(12.0);
            answer = match &dialog.kind {
                DialogKind::Text { hint, ok, .. } => self.text_dialog(ui, &dialog, hint, ok, fresh),
                DialogKind::Buttons(buttons) => buttons_dialog(ui, &dialog, buttons),
                DialogKind::Hotkey => self.hotkey_dialog(ui, &dialog),
            };
        });
        if let Some(answer) = answer {
            self.core.answer(dialog.id, answer);
        }
    }

    fn text_dialog(&mut self, ui: &mut Ui, dialog: &Dialog, hint: &str, ok: &str, fresh: bool) -> Option<Answer> {
        theme::label(ui, &dialog.message, 13.0, Weight::Regular, MUTED);
        ui.add_space(8.0);
        let id = Id::unique("dialog text");
        theme::input(ui, id, ui.available_width(), "", "", &mut self.dialog.text);
        if fresh {
            ui.memory_mut(|m| m.request_focus(id));
            // The suggested text is selected, so typing replaces it.
            let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            let end = text::CCursor::new(self.dialog.text.chars().count());
            state.cursor.set_char_range(Some(text::CCursorRange::two(text::CCursor::default(), end)));
            state.store(ui.ctx(), id);
        }
        if !hint.is_empty() {
            ui.add_space(10.0);
            theme::hint(ui, hint);
        }
        ui.add_space(18.0);
        let text = self.dialog.text.trim().to_string();
        let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        let mut answer = escape.then_some(Answer::Cancelled);
        both_ends(ui, 36.0, |_| {}, |ui| {
            if (button("", ok).primary().min_width(96.0).enabled(!text.is_empty()).show(ui) || enter) && !text.is_empty() {
                answer = Some(Answer::Text(text));
            }
            ui.add_space(10.0);
            if button("", "Annuler").min_width(96.0).show(ui) {
                answer = Some(Answer::Cancelled);
            }
        });
        answer
    }

    fn hotkey_dialog(&mut self, ui: &mut Ui, dialog: &Dialog) -> Option<Answer> {
        theme::label(ui, &dialog.message, 13.0, Weight::Regular, MUTED);
        ui.add_space(12.0);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::hover());
        ui.painter().rect_filled(rect, 10.0, theme::PANEL2);
        let shown = if self.dialog.hotkey.is_empty() { "…" } else { &self.dialog.hotkey };
        theme::text_in(ui, rect, Align2::CENTER_CENTER, shown, font(22.0, Weight::Bold), ACCENT, 1);
        ui.add_space(14.0);
        theme::hint(ui, "Appuie sur la combinaison voulue (ex. Ctrl + Alt + 1, ou une touche F1-F12 / pavé numérique seule).\nÉchap : annuler · Retour arrière : supprimer le raccourci.");
        ui.add_space(14.0);
        let mut answer = None;
        both_ends(ui, 34.0, |_| {}, |ui| {
            if button("", "Annuler").min_width(96.0).show(ui) {
                answer = Some(Answer::Cancelled);
            }
        });

        // Read from the keyboard itself: some keys never reach a window as ordinary key presses.
        ui.ctx().request_repaint_after(Duration::from_millis(16));
        let focused = ui.input(|i| i.focused);
        let (modifiers, pressed) = self.dialog.keys.poll();
        let Some(vk) = pressed.filter(|_| focused) else {
            if modifiers != 0 && focused {
                self.dialog.hotkey = hotkey::modifiers_text(modifiers) + "…";
            } else if self.dialog.hotkey.ends_with('…') {
                self.dialog.hotkey.clear();
            }
            return answer;
        };
        const BACKSPACE: u32 = 0x08;
        const ESCAPE: u32 = 0x1B;
        const DELETE: u32 = 0x2E;
        match (modifiers, vk) {
            (0, ESCAPE) => answer = Some(Answer::Cancelled),
            (0, BACKSPACE | DELETE) => answer = Some(Answer::ClearHotkey),
            (0, _) if !Hotkey::can_stand_alone(vk) => self.dialog.hotkey = "Ajoute Ctrl, Alt ou Maj".into(),
            _ => answer = Some(Answer::Hotkey(Hotkey { modifiers, vk })),
        }
        answer
    }
}

fn buttons_dialog(ui: &mut Ui, dialog: &Dialog, buttons: &[&'static str]) -> Option<Answer> {
    ui.add(Label::new(RichText::new(&dialog.message).line_height(Some(19.0))).wrap());
    ui.add_space(18.0);
    let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    let mut answer = if escape {
        Some(Answer::Cancelled)
    } else {
        enter.then(|| Answer::Button(buttons.len() - 1))
    };
    both_ends(ui, 36.0, |_| {}, |ui| {
        for (i, text) in buttons.iter().enumerate().rev() {
            let main = i == buttons.len() - 1;
            let shown = button("", text).min_width(96.0);
            if if main { shown.primary() } else { shown }.show(ui) {
                answer = Some(Answer::Button(i));
            }
            ui.add_space(10.0);
        }
    });
    answer
}

/// Notices keys as they go down, whatever window has the keyboard.
#[derive(Default)]
struct KeyWatcher {
    /// Keys down at the last look; `None` before the first one.
    down: Option<Vec<bool>>,
}

impl KeyWatcher {
    /// Modifiers held now, and a usable key that has just been pressed.
    fn poll(&mut self) -> (u32, Option<u32>) {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        let is_down = |vk: u32| unsafe { GetAsyncKeyState(vk as i32) } < 0;
        let now: Vec<bool> = (0..256).map(is_down).collect();
        let held = |keys: &[usize], bit: u32| if keys.iter().any(|k| now[*k]) { bit } else { 0 };
        let modifiers = held(&[0x12], hotkey::ALT)
            | held(&[0x11], hotkey::CTRL)
            | held(&[0x10], hotkey::SHIFT)
            | held(&[0x5B, 0x5C], hotkey::WIN);
        let before = self.down.replace(now.clone()).unwrap_or(now.clone());
        let pressed = (0..256u32).find(|vk| {
            let at = *vk as usize;
            now[at] && !before[at] && !Hotkey::is_modifier(*vk) && Hotkey::is_usable(*vk)
        });
        (modifiers, pressed)
    }
}

pub fn run(instance: InstanceLock) -> eframe::Result {
    let viewport = ViewportBuilder::default()
        .with_title("VoxForge")
        .with_inner_size([1280.0, 840.0])
        .with_min_inner_size([1000.0, 640.0])
        .with_decorations(false)
        .with_has_shadow(true)
        // The icon comes from the program itself (see window.rs).
        .with_icon(IconData::default());
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    eframe::run_native(
        "VoxForge",
        options,
        Box::new(|cc| {
            Ok(Box::new(App::new(cc, instance).ok_or("no native window")?))
        }),
    )
}

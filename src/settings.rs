//! User choices, stored as JSON in %AppData%\VoxForge (same file and keys since the first versions).

use crate::audio::effects::EffectBank;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

/// Optional side profile from the VOXFORGE_PROFILE environment variable, for test builds: it gets its own
/// data folder and its own single-instance lock, so it runs next to the installed app without touching it.
pub static PROFILE: LazyLock<Option<String>> = LazyLock::new(|| {
    let name: String = std::env::var("VOXFORGE_PROFILE").unwrap_or_default().chars().filter(|c| c.is_alphanumeric()).collect();
    (!name.is_empty()).then_some(name)
});

pub static DATA_FOLDER: LazyLock<PathBuf> = LazyLock::new(|| {
    let name = PROFILE.as_ref().map_or("VoxForge".to_string(), |p| format!("VoxForge-{p}"));
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(name)
});

pub fn local_app_data() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
}

/// Saved state of one effect.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "PascalCase", default)]
pub struct EffectState {
    pub enabled: bool,
    pub values: BTreeMap<String, f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub mic_id: Option<String>,
    /// An empty id means "no output", chosen by the user; `None` picks the virtual cable.
    pub output_id: Option<String>,
    pub monitor_id: Option<String>,
    pub monitor_enabled: bool,
    pub preset: Option<String>,
    pub effects_enabled: bool,
    /// `None` on first run: the selected voice decides.
    pub effects: Option<BTreeMap<String, EffectState>>,
    pub input_gain: f64,
    pub soundboard_volume: f64,
    pub board: Option<String>,
    /// Last page shown: voices, effects, sounds, sources or settings.
    pub page: Option<String>,
    /// Closing the window keeps VoxForge running in the notification area.
    pub close_to_tray: bool,
    pub tray_hint_shown: bool,
    /// Check GitHub for new versions and install them when the app quits.
    pub auto_update: bool,
    /// Target id ("action:…", "voice:…", "pad:…") to serialised hotkey. `None` on first run: defaults apply.
    pub hotkeys: Option<BTreeMap<String, String>>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mic_id: None,
            output_id: None,
            monitor_id: None,
            monitor_enabled: false,
            preset: Some("Grande salle".into()),
            effects_enabled: true,
            effects: None,
            input_gain: 1.0,
            soundboard_volume: 0.8,
            board: None,
            page: None,
            close_to_tray: true,
            tray_hint_shown: false,
            auto_update: true,
            hotkeys: None,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let Ok(text) = std::fs::read_to_string(DATA_FOLDER.join("settings.json")) else { return Self::default() };
        Self::parse(&text)
    }

    /// Unreadable settings start over from the defaults.
    fn parse(text: &str) -> Self {
        serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default()
    }

    /// Best effort. Written beside the old file first, so a crash cannot leave half a file.
    pub fn save(&self) {
        let file = DATA_FOLDER.join("settings.json");
        let fresh = DATA_FOLDER.join("settings.json.new");
        let _ = std::fs::create_dir_all(&*DATA_FOLDER);
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(&fresh, text).and_then(|()| std::fs::rename(&fresh, &file));
        }
    }

    pub fn capture_effects(&mut self, bank: &EffectBank) {
        self.effects_enabled = bank.enabled();
        let state = |e: &crate::audio::effects::Effect| EffectState {
            enabled: e.enabled(),
            values: e.params.iter().map(|p| (p.id.to_string(), p.get())).collect(),
        };
        self.effects = Some(bank.all.iter().map(|e| (e.id.to_string(), state(e))).collect());
    }

    /// Returns false when nothing was saved yet.
    pub fn restore_effects(&self, bank: &EffectBank) -> bool {
        bank.set_enabled(self.effects_enabled);
        let Some(saved) = &self.effects else { return false };
        for effect in &bank.all {
            effect.reset_all();
            let Some(state) = saved.get(effect.id) else { continue };
            for (id, value) in &state.values {
                if let Some(p) = effect.param(id) {
                    p.set(*value);
                }
            }
            effect.set_enabled(state.enabled);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_settings_of_earlier_versions() {
        let s = Settings::parse(
            r#"{"MicId":"m","OutputId":"","MonitorId":null,"MonitorEnabled":true,"Preset":"D\u00E9mon","EffectsEnabled":false,
                "Effects":{"pitch":{"Enabled":true,"Values":{"semitones":7,"mix":0.5}}},"InputGain":2,"SoundboardVolume":0.4,
                "Board":"Mes sons","Page":"sounds","CloseToTray":false,"TrayHintShown":true,
                "Hotkeys":{"action:toggleMute":"3:M"}}"#,
        );
        assert_eq!((s.preset.as_deref(), s.input_gain, s.close_to_tray, s.auto_update), (Some("Démon"), 2.0, false, true));
        let bank = EffectBank::new();
        assert!(s.restore_effects(&bank));
        assert!(!bank.enabled() && bank.find("pitch").unwrap().enabled());
        assert_eq!(bank.find("pitch").unwrap().param("semitones").unwrap().get(), 7.0);

        let mut again = s.clone();
        again.capture_effects(&bank);
        let text = serde_json::to_string(&again).unwrap();
        assert!(text.contains(r#""MicId":"m""#) && text.contains(r#""semitones":7.0"#));
    }
}

//! A key plus modifiers. Saved as "modifiers:key", with the key names and modifier bits of the WPF versions
//! of VoxForge, so hotkeys chosen back then keep working.

pub const ALT: u32 = 1;
pub const CTRL: u32 = 2;
pub const SHIFT: u32 = 4;
pub const WIN: u32 = 8;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hotkey {
    /// ALT, CTRL, SHIFT and WIN bits; the same ones `RegisterHotKey` takes.
    pub modifiers: u32,
    /// Windows virtual key code.
    pub vk: u32,
}

/// Saved name, virtual key code, and how the key is shown (French).
const NAMED: &[(&str, u32, &str)] = &[
    ("Back", 0x08, "Retour arrière"),
    ("Tab", 0x09, "Tab"),
    ("Return", 0x0D, "Entrée"),
    ("Pause", 0x13, "Pause"),
    ("Capital", 0x14, "Verr. maj"),
    ("Escape", 0x1B, "Échap"),
    ("Space", 0x20, "Espace"),
    ("PageUp", 0x21, "Page préc."),
    ("Next", 0x22, "Page suiv."),
    ("End", 0x23, "Fin"),
    ("Home", 0x24, "Début"),
    ("Left", 0x25, "←"),
    ("Up", 0x26, "↑"),
    ("Right", 0x27, "→"),
    ("Down", 0x28, "↓"),
    ("Snapshot", 0x2C, "Impr. écran"),
    ("Insert", 0x2D, "Inser"),
    ("Delete", 0x2E, "Suppr"),
    ("Apps", 0x5D, "Menu"),
    ("Multiply", 0x6A, "Pavé *"),
    ("Add", 0x6B, "Pavé +"),
    ("Separator", 0x6C, "Pavé sép."),
    ("Subtract", 0x6D, "Pavé -"),
    ("Decimal", 0x6E, "Pavé ."),
    ("Divide", 0x6F, "Pavé /"),
    ("NumLock", 0x90, "Verr. num"),
    ("Scroll", 0x91, "Arrêt défil"),
    ("BrowserBack", 0xA6, "Navigateur ←"),
    ("BrowserForward", 0xA7, "Navigateur →"),
    ("VolumeMute", 0xAD, "Muet"),
    ("VolumeDown", 0xAE, "Volume -"),
    ("VolumeUp", 0xAF, "Volume +"),
    ("MediaNextTrack", 0xB0, "Piste suiv."),
    ("MediaPreviousTrack", 0xB1, "Piste préc."),
    ("MediaStop", 0xB2, "Stop média"),
    ("MediaPlayPause", 0xB3, "Lecture/pause"),
    ("Oem1", 0xBA, ""),
    ("OemPlus", 0xBB, ""),
    ("OemComma", 0xBC, ""),
    ("OemMinus", 0xBD, ""),
    ("OemPeriod", 0xBE, ""),
    ("OemQuestion", 0xBF, ""),
    ("Oem3", 0xC0, ""),
    ("OemOpenBrackets", 0xDB, ""),
    ("Oem5", 0xDC, ""),
    ("Oem6", 0xDD, ""),
    ("OemQuotes", 0xDE, ""),
    ("Oem8", 0xDF, ""),
    ("OemBackslash", 0xE2, ""),
];

/// Other names .NET may have written for the same keys.
const ALIASES: &[(&str, &str)] = &[
    ("Prior", "PageUp"),
    ("PageDown", "Next"),
    ("Enter", "Return"),
    ("CapsLock", "Capital"),
    ("PrintScreen", "Snapshot"),
    ("OemSemicolon", "Oem1"),
    ("Oem2", "OemQuestion"),
    ("OemTilde", "Oem3"),
    ("Oem4", "OemOpenBrackets"),
    ("OemPipe", "Oem5"),
    ("OemCloseBrackets", "Oem6"),
    ("Oem7", "OemQuotes"),
    ("Oem102", "OemBackslash"),
];

impl Hotkey {
    pub fn parse(text: &str) -> Option<Self> {
        let (modifiers, key) = text.split_once(':')?;
        Some(Self { modifiers: modifiers.parse().ok()?, vk: vk_from_name(key)? })
    }

    pub fn serialize(self) -> Option<String> {
        Some(format!("{}:{}", self.modifiers, name_from_vk(self.vk)?))
    }

    /// Keys that are safe to use alone, without stealing normal typing.
    pub fn can_stand_alone(vk: u32) -> bool {
        matches!(vk, 0x70..=0x87 | 0x60..=0x6F | 0x13 | 0x21..=0x24 | 0x2D | 0x91)
    }

    pub fn is_modifier(vk: u32) -> bool {
        matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
    }

    /// Can be saved, so it can be offered as a hotkey.
    pub fn is_usable(vk: u32) -> bool {
        name_from_vk(vk).is_some()
    }
}

/// "Ctrl + Alt + " for the modifiers alone.
pub fn modifiers_text(modifiers: u32) -> String {
    [(CTRL, "Ctrl + "), (ALT, "Alt + "), (SHIFT, "Maj + "), (WIN, "Win + ")]
        .iter()
        .filter(|(bit, _)| modifiers & bit != 0)
        .map(|(_, text)| *text)
        .collect()
}

impl std::fmt::Display for Hotkey {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&modifiers_text(self.modifiers))?;
        match self.vk {
            0x30..=0x39 | 0x41..=0x5A => write!(f, "{}", self.vk as u8 as char),
            0x60..=0x69 => write!(f, "Pavé {}", self.vk - 0x60),
            0x70..=0x87 => write!(f, "F{}", self.vk - 0x6F),
            vk => match NAMED.iter().find(|n| n.1 == vk) {
                Some((_, _, shown)) if !shown.is_empty() => f.write_str(shown),
                // Punctuation sits elsewhere on every keyboard layout: ask Windows what this key types.
                _ => f.write_str(&typed_by(vk).unwrap_or_else(|| format!("Touche {vk}"))),
            },
        }
    }
}

fn typed_by(vk: u32) -> Option<String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{MapVirtualKeyW, MAPVK_VK_TO_CHAR};
    let c = char::from_u32(unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) } & 0xFFFF)?;
    (!c.is_control()).then(|| c.to_string())
}

fn name_from_vk(vk: u32) -> Option<String> {
    Some(match vk {
        0x30..=0x39 => format!("D{}", vk - 0x30),
        0x41..=0x5A => (vk as u8 as char).to_string(),
        0x60..=0x69 => format!("NumPad{}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => NAMED.iter().find(|n| n.1 == vk)?.0.to_string(),
    })
}

fn vk_from_name(name: &str) -> Option<u32> {
    let name = ALIASES.iter().find(|a| a.0 == name).map_or(name, |a| a.1);
    if let Some(named) = NAMED.iter().find(|n| n.0 == name) {
        return Some(named.1);
    }
    (0x30..=0x87).find(|vk| name_from_vk(*vk).as_deref() == Some(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_wpf_names() {
        for (text, shown) in [
            ("3:E", "Ctrl + Alt + E"),
            ("3:Right", "Ctrl + Alt + →"),
            ("0:F13", "F13"),
            ("4:D1", "Maj + 1"),
            ("0:NumPad7", "Pavé 7"),
            ("0:PageUp", "Page préc."),
        ] {
            let hotkey = Hotkey::parse(text).unwrap();
            assert_eq!(hotkey.to_string(), shown);
            assert_eq!(hotkey.serialize().unwrap(), text);
        }
        assert_eq!(Hotkey::parse("2:PageDown"), Hotkey::parse("2:Next"));
        assert_eq!(Hotkey::parse("x"), None);
        assert!((0..256).filter(|vk| Hotkey::is_usable(*vk)).all(|vk| vk_from_name(&name_from_vk(vk).unwrap()) == Some(vk)));
    }
}

//! VoxForge: a real-time voice changer and soundboard for Windows.
#![windows_subsystem = "windows"]

mod audio;
mod boards;
mod cable;
mod core;
mod hotkey;
mod links;
mod net;
mod settings;
mod shell;
mod sources;
mod theme;
mod ui;
mod updater;
mod window;

fn main() {
    // Starting VoxForge again only brings the running one back to the front.
    let Some(instance) = shell::InstanceLock::take() else { return };
    if let Err(e) = ui::run(instance) {
        use windows::core::{w, HSTRING};
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
        let text = format!("VoxForge n'a pas pu ouvrir sa fenêtre : {e}\n\nMets à jour le pilote de ta carte graphique puis réessaie.");
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("VoxForge"), MB_ICONERROR) };
    }
}

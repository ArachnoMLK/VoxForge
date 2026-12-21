pub mod decode;
pub mod devices;
pub mod effects;
pub mod engine;
pub mod packs;
mod rng;
pub mod soundboard;
pub mod voices;

/// Prepares the calling thread for Windows audio objects. Harmless when already done.
pub fn init_com() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

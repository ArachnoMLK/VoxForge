//! The main window as Windows sees it: shown, hidden, its icon and its rounded dark frame.

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use std::num::NonZeroIsize;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Window {
    handle: NonZeroIsize,
    hidden: AtomicBool,
}

impl Window {
    pub fn of(owner: &impl HasWindowHandle) -> Option<Self> {
        let RawWindowHandle::Win32(raw) = owner.window_handle().ok()?.as_raw() else { return None };
        let window = Self { handle: raw.hwnd, hidden: AtomicBool::new(false) };
        window.dress();
        Some(window)
    }

    fn hwnd(&self) -> HWND {
        HWND(self.handle.get() as _)
    }

    fn dress(&self) {
        let (dark, round) = (1i32, DWMWCP_ROUND);
        unsafe {
            // Windows 10 ignores the corners.
            let _ = DwmSetWindowAttribute(self.hwnd(), DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(self.hwnd(), DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
            let Ok(module) = GetModuleHandleW(None) else { return };
            for (which, width, height) in [(ICON_SMALL, SM_CXSMICON, SM_CYSMICON), (ICON_BIG, SM_CXICON, SM_CYICON)] {
                let size = (GetSystemMetrics(width), GetSystemMetrics(height));
                // Icon resource 1 is the app icon (see build.rs).
                if let Ok(icon) = LoadImageW(Some(module.into()), PCWSTR(1 as _), IMAGE_ICON, size.0, size.1, LR_DEFAULTCOLOR) {
                    SendMessageW(self.hwnd(), WM_SETICON, Some(WPARAM(which as usize)), Some(LPARAM(icon.0 as isize)));
                }
            }
        }
    }

    pub fn show(&self) {
        self.hidden.store(false, Relaxed);
        unsafe {
            let how = if IsIconic(self.hwnd()).as_bool() { SW_RESTORE } else { SW_SHOW };
            let _ = ShowWindow(self.hwnd(), how);
            let _ = SetForegroundWindow(self.hwnd());
        }
    }

    pub fn hide(&self) {
        self.hidden.store(true, Relaxed);
        let _ = unsafe { ShowWindow(self.hwnd(), SW_HIDE) };
    }

    /// The window is on the screen: not hidden and not minimised.
    pub fn is_shown(&self) -> bool {
        !self.hidden.load(Relaxed) && !unsafe { IsIconic(self.hwnd()) }.as_bool()
    }
}

// For the native file dialogs, which open in front of the window.
impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = RawWindowHandle::Win32(Win32WindowHandle::new(self.handle));
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl HasDisplayHandle for Window {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

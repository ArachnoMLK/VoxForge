//! What ties VoxForge to Windows outside its window: the notification-area icon, system-wide hotkeys, and the
//! single-instance lock. Icon and hotkeys live on a thread of their own with a hidden window, so they answer
//! even while the main window is hidden.

use crate::hotkey::Hotkey;
use crate::settings::PROFILE;
use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver, Sender};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_COMMANDS: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;

#[derive(Clone, Debug, PartialEq)]
pub enum ShellEvent {
    /// Target id of the hotkey pressed.
    Hotkey(String),
    Open,
    ToggleEngine,
    ToggleEffects,
    ToggleMute,
    Quit,
    /// Windows is shutting down or the user is signing out.
    SessionEnding,
}

#[derive(Clone, Copy, PartialEq)]
pub struct TrayState {
    pub running: bool,
    pub effects: bool,
    pub muted: bool,
}

enum Command {
    /// Replaces every hotkey; answers with the targets Windows refused (usually: taken by another app).
    Hotkeys(Vec<(String, Hotkey)>, Sender<Vec<String>>),
    State(TrayState),
    Notify(String, String),
    RemoveIcon(Sender<()>),
}

#[derive(Clone)]
pub struct Shell {
    window: isize,
    commands: Sender<Command>,
}

impl Shell {
    /// `handler` runs on the shell's own thread.
    pub fn start(handler: impl Fn(ShellEvent) + Send + 'static) -> Option<Self> {
        let (commands, inbox) = channel();
        let (ready, wait) = channel();
        std::thread::spawn(move || unsafe {
            let Ok(window) = create_window() else { return };
            let state = State {
                window,
                inbox,
                handler: Box::new(handler),
                hotkeys: Vec::new(),
                tray: TrayState { running: false, effects: true, muted: false },
                icon: load_icon(),
                taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            };
            state.show_icon(NIM_ADD);
            STATE.with(|s| *s.borrow_mut() = Some(state));
            let _ = ready.send(window.0 as isize);
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        });
        Some(Self { window: wait.recv().ok()?, commands })
    }

    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
        let _ = unsafe { PostMessageW(Some(HWND(self.window as _)), WM_COMMANDS, WPARAM(0), LPARAM(0)) };
    }

    pub fn set_hotkeys(&self, hotkeys: Vec<(String, Hotkey)>) -> Vec<String> {
        let (answer, wait) = channel();
        self.send(Command::Hotkeys(hotkeys, answer));
        wait.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or_default()
    }

    pub fn set_state(&self, state: TrayState) {
        self.send(Command::State(state));
    }

    pub fn notify(&self, title: &str, message: &str) {
        self.send(Command::Notify(title.into(), message.into()));
    }

    /// Waits until the icon is gone, so none stays behind after the app has quit.
    pub fn remove_icon(&self) {
        let (answer, wait) = channel();
        self.send(Command::RemoveIcon(answer));
        let _ = wait.recv_timeout(std::time::Duration::from_secs(1));
    }
}

struct State {
    window: HWND,
    inbox: Receiver<Command>,
    handler: Box<dyn Fn(ShellEvent)>,
    /// Target ids; the position is the id registered with Windows.
    hotkeys: Vec<Option<String>>,
    tray: TrayState,
    icon: HICON,
    taskbar_created: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

impl State {
    fn icon_data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        let state = match self.tray {
            TrayState { running: false, .. } => "à l'arrêt",
            TrayState { muted: true, .. } => "micro coupé",
            TrayState { effects: true, .. } => "en direct",
            _ => "en direct, sans effet",
        };
        fill(&mut data.szTip, &format!("VoxForge · {state}"));
        data
    }

    fn show_icon(&self, action: NOTIFY_ICON_MESSAGE) {
        let _ = unsafe { Shell_NotifyIconW(action, &self.icon_data()) };
    }

    unsafe fn run(&mut self, command: Command) {
        match command {
            Command::Hotkeys(wanted, answer) => {
                for id in 0..self.hotkeys.len() {
                    let _ = UnregisterHotKey(Some(self.window), id as i32);
                }
                self.hotkeys.clear();
                let mut refused = Vec::new();
                for (target, hotkey) in wanted {
                    let id = self.hotkeys.len() as i32;
                    let modifiers = HOT_KEY_MODIFIERS(hotkey.modifiers) | MOD_NOREPEAT;
                    match RegisterHotKey(Some(self.window), id, modifiers, hotkey.vk) {
                        Ok(()) => self.hotkeys.push(Some(target)),
                        Err(_) => {
                            self.hotkeys.push(None);
                            refused.push(target);
                        }
                    }
                }
                let _ = answer.send(refused);
            }
            Command::State(state) => {
                self.tray = state;
                self.show_icon(NIM_MODIFY);
            }
            Command::Notify(title, message) => {
                let mut data = self.icon_data();
                data.uFlags |= NIF_INFO;
                data.dwInfoFlags = NIIF_INFO;
                fill(&mut data.szInfoTitle, &title);
                fill(&mut data.szInfo, &message);
                let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
            }
            Command::RemoveIcon(answer) => {
                self.show_icon(NIM_DELETE);
                let _ = answer.send(());
            }
        }
    }
}

/// Copies a text into a fixed Windows buffer, cut to fit and always ended by a zero.
fn fill(buffer: &mut [u16], text: &str) {
    buffer.fill(0);
    let room = buffer.len() - 1;
    for (slot, unit) in buffer[..room].iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
    }
}

unsafe fn create_window() -> windows::core::Result<HWND> {
    let instance: HINSTANCE = GetModuleHandleW(None)?.into();
    let class = w!("VoxForgeShell");
    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: instance, lpszClassName: class, ..Default::default() });
    CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("VoxForge"), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None)
}

unsafe fn load_icon() -> HICON {
    let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
    let own = GetModuleHandleW(None).and_then(|module| {
        // Icon resource 1 is the app icon (see build.rs).
        LoadImageW(Some(module.into()), PCWSTR(1 as _), IMAGE_ICON, width, height, LR_DEFAULTCOLOR)
    });
    match own {
        Ok(icon) => HICON(icon.0),
        Err(_) => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // The handler runs while the state is not borrowed: it may send commands, and menus pump messages.
    let emit = |event: ShellEvent| {
        let handler = STATE.with(|s| s.borrow_mut().as_mut().map(|s| std::mem::replace(&mut s.handler, Box::new(|_| {}))));
        if let Some(handler) = handler {
            handler(event);
            STATE.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    s.handler = handler;
                }
            });
        }
    };
    match message {
        WM_COMMANDS => STATE.with(|s| {
            if let Some(state) = s.borrow_mut().as_mut() {
                while let Ok(command) = state.inbox.try_recv() {
                    state.run(command);
                }
            }
        }),
        WM_HOTKEY => {
            let target = STATE.with(|s| s.borrow().as_ref()?.hotkeys.get(w.0)?.clone());
            if let Some(target) = target {
                emit(ShellEvent::Hotkey(target));
            }
        }
        WM_TRAY => match l.0 as u32 {
            WM_LBUTTONUP => emit(ShellEvent::Open),
            WM_RBUTTONUP => {
                if let Some(event) = show_menu(window) {
                    emit(event);
                }
            }
            _ => {}
        },
        WM_ENDSESSION if w.0 != 0 => emit(ShellEvent::SessionEnding),
        _ => {
            // Explorer restarted: the icon has to be added again.
            STATE.with(|s| {
                if let Some(state) = s.try_borrow().ok().as_deref().and_then(Option::as_ref) {
                    if message == state.taskbar_created {
                        state.show_icon(NIM_ADD);
                    }
                }
            });
            return DefWindowProcW(window, message, w, l);
        }
    }
    LRESULT(0)
}

unsafe fn show_menu(window: HWND) -> Option<ShellEvent> {
    let state = STATE.with(|s| s.borrow().as_ref().map(|s| s.tray))?;
    let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
    let engine = if state.running { "Arrêter la voix" } else { "Démarrer la voix" };
    let items = [
        ("Ouvrir VoxForge", MF_STRING, Some(ShellEvent::Open)),
        ("", MF_SEPARATOR, None),
        (engine, MF_STRING, Some(ShellEvent::ToggleEngine)),
        ("Effets activés", check(state.effects), Some(ShellEvent::ToggleEffects)),
        ("Micro coupé", check(state.muted), Some(ShellEvent::ToggleMute)),
        ("", MF_SEPARATOR, None),
        ("Quitter", MF_STRING, Some(ShellEvent::Quit)),
    ];
    let menu = CreatePopupMenu().ok()?;
    for (i, (text, flags, _)) in items.iter().enumerate() {
        let _ = AppendMenuW(menu, *flags, i + 1, &HSTRING::from(*text));
    }
    let _ = SetMenuDefaultItem(menu, 1, 0);
    let mut at = POINT::default();
    let _ = GetCursorPos(&mut at);
    let _ = SetForegroundWindow(window); // so the menu closes when the user clicks elsewhere
    let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, None, window, None);
    let _ = DestroyMenu(menu);
    items.into_iter().nth((chosen.0 as usize).checked_sub(1)?)?.2
}

// ---------------------------------------------------------------- single instance

/// Held while VoxForge runs; a second start finds it taken.
pub struct InstanceLock {
    mutex: HANDLE,
    show: HANDLE,
}

// Plain handles: Windows lets any thread use them.
unsafe impl Send for InstanceLock {}
unsafe impl Sync for InstanceLock {}

impl InstanceLock {
    /// `None` when VoxForge already runs; that instance is asked to show itself.
    pub fn take() -> Option<Self> {
        let suffix = PROFILE.as_ref().map_or(String::new(), |p| format!(".{p}"));
        unsafe {
            let show = CreateEventW(None, false, false, &HSTRING::from(format!("VoxForge.ShowWindow{suffix}"))).ok()?;
            let mutex = CreateMutexW(None, true, &HSTRING::from(format!("VoxForge.SingleInstance{suffix}"))).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = SetEvent(show);
                return None;
            }
            Some(Self { mutex, show })
        }
    }

    /// Calls `shown` every time another start of VoxForge asks for the window.
    pub fn on_show_request(&self, shown: impl Fn() + Send + 'static) {
        let event = self.show.0 as isize;
        std::thread::spawn(move || loop {
            if unsafe { WaitForSingleObject(HANDLE(event as _), INFINITE) } != WAIT_OBJECT_0 {
                return;
            }
            shown();
        });
    }

    /// Lets a new instance start while this one is still closing.
    pub fn release(&self) {
        let _ = unsafe { CloseHandle(self.mutex) };
    }
}

/// Opens a web page in the user's browser.
pub fn open_page(url: &str) {
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL) };
}

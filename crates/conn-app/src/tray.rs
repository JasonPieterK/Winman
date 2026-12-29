//! The icon beside the clock, with Open, ALL OFF and Quit.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::channel::mpsc::UnboundedSender;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    FindWindowW, GetCursorPos, GetMessageW, IDI_APPLICATION, LoadIconW, MF_SEPARATOR, MF_STRING,
    MSG, PostMessageW, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
    WM_HOTKEY, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
};
use windows::core::{PCWSTR, w};

use crate::worker::{Event, Tray};

const ICON_MESSAGE: u32 = WM_APP + 1;
/// Take or give back the shortcut that shows the window.
const HOTKEY_MESSAGE: u32 = WM_APP + 2;
const HOTKEY: i32 = 1;
static HOTKEY_WANTED: AtomicBool = AtomicBool::new(false);
static HOTKEY_KEY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(67);
const OPEN: usize = 1;
const ALL_OFF: usize = 2;
const QUIT: usize = 3;
const MONITOR: usize = 4;

static EVENTS: OnceLock<UnboundedSender<Event>> = OnceLock::new();
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

fn send(what: Tray) {
    if let Some(events) = EVENTS.get() {
        let _ = events.unbounded_send(Event::Tray(what));
    }
}

fn data(window: HWND) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: ICON_MESSAGE,
        ..Default::default()
    };
    // Icon 1 is the program's own, put there by the build.
    // SAFETY: loading an icon from our own file, or a stock one.
    data.hIcon = unsafe {
        GetModuleHandleW(None)
            .ok()
            .and_then(|own| LoadIconW(Some(own.into()), PCWSTR(1 as _)).ok())
            .or_else(|| LoadIconW(None, IDI_APPLICATION).ok())
            .unwrap_or_default()
    };
    for (to, from) in data.szTip.iter_mut().zip("Conn".encode_utf16()) {
        *to = from;
    }
    data
}

fn add(window: HWND) {
    // SAFETY: the data is complete and describes our own window.
    let _ = unsafe { Shell_NotifyIconW(NIM_ADD, &data(window)) };
}

fn menu(window: HWND) {
    // SAFETY: the menu is made, shown and destroyed here.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, OPEN, w!("Open Conn"));
        let _ = AppendMenuW(menu, MF_STRING, MONITOR, w!("Small monitor"));
        let _ = AppendMenuW(menu, MF_STRING, ALL_OFF, w!("ALL OFF"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, QUIT, w!("Quit Conn"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu would not close when you click elsewhere.
        let _ = SetForegroundWindow(window);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            at.x,
            at.y,
            None,
            window,
            None,
        );
        let _ = DestroyMenu(menu);
        match chosen.0 as usize {
            OPEN => send(Tray::Open),
            ALL_OFF => send(Tray::AllOff),
            QUIT => send(Tray::Quit),
            MONITOR => send(Tray::Monitor),
            _ => {}
        }
    }
}

unsafe extern "system" fn handle(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == ICON_MESSAGE {
        match lparam.0 as u32 {
            WM_LBUTTONUP => send(Tray::Open),
            WM_RBUTTONUP => menu(window),
            _ => {}
        }
        return LRESULT(0);
    }
    if message == WM_HOTKEY {
        send(Tray::Toggle);
        return LRESULT(0);
    }
    if message == HOTKEY_MESSAGE {
        apply_hotkey(window);
        return LRESULT(0);
    }
    // Explorer restarted, so the icon has to be put back.
    if TASKBAR_CREATED.get() == Some(&message) {
        add(window);
    }
    // SAFETY: the arguments are passed on as they came.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Ctrl+Alt+C. Runs on the icon's own thread, which gets the presses.
fn apply_hotkey(window: HWND) {
    // SAFETY: registers and removes a shortcut of our own window.
    unsafe {
        let _ = UnregisterHotKey(Some(window), HOTKEY);
        if HOTKEY_WANTED.load(Ordering::Relaxed)
            && RegisterHotKey(
                Some(window),
                HOTKEY,
                MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                HOTKEY_KEY.load(Ordering::Relaxed),
            )
            .is_err()
        {
            balloon(window, "Another program already uses those keys.");
        }
    }
}

fn own() -> Option<HWND> {
    // SAFETY: finds our own hidden window.
    unsafe { FindWindowW(w!("ConnTray"), w!("Conn tray")) }.ok()
}

fn fill(to: &mut [u16], from: &str) {
    let room = to.len() - 1;
    to.fill(0);
    for (to, from) in to[..room].iter_mut().zip(from.encode_utf16()) {
        *to = from;
    }
}

fn balloon(window: HWND, words: &str) {
    let mut data = data(window);
    data.uFlags = NIF_INFO;
    fill(&mut data.szInfoTitle, "Conn");
    fill(&mut data.szInfo, words);
    // SAFETY: the data is complete and describes our own icon.
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
}

/// Show a Windows notice from the icon.
pub fn notify(words: &str) {
    if let Some(window) = own() {
        balloon(window, words);
    }
}

/// What the icon says when the pointer is over it.
pub fn status(words: &str) {
    if let Some(window) = own() {
        let mut data = data(window);
        data.uFlags = NIF_TIP;
        fill(&mut data.szTip, words);
        // SAFETY: as above.
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }
}

/// Turn the Ctrl+Alt+C shortcut on or off.
pub fn hotkey(on: bool, key: &str) {
    // A letter's or digit's key code is its capital's character code.
    let code = key.chars().next().unwrap_or('C').to_ascii_uppercase();
    HOTKEY_KEY.store(u32::from(code), Ordering::Relaxed);
    HOTKEY_WANTED.store(on, Ordering::Relaxed);
    if let Some(window) = own() {
        // SAFETY: a message of our own to our own window.
        let _ = unsafe { PostMessageW(Some(window), HOTKEY_MESSAGE, WPARAM(0), LPARAM(0)) };
    }
}

/// Show the icon until the program ends.
pub fn start(events: UnboundedSender<Event>) {
    let _ = EVENTS.set(events);
    std::thread::spawn(|| {
        // SAFETY: the class and window live on this thread, which runs their
        // messages until the program ends.
        unsafe {
            let Ok(own) = GetModuleHandleW(None) else {
                return;
            };
            let class = WNDCLASSW {
                lpfnWndProc: Some(handle),
                hInstance: own.into(),
                lpszClassName: w!("ConnTray"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
            // A hidden window, not a message-only one: it must hear broadcasts.
            let Ok(window) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("ConnTray"),
                w!("Conn tray"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(own.into()),
                None,
            ) else {
                return;
            };
            add(window);
            apply_hotkey(window);
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        }
    });
}

/// Take the icon away before the program ends, so no dead one stays behind.
pub fn remove() {
    // SAFETY: finds our own hidden window and removes its icon.
    unsafe {
        if let Some(window) = own() {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data(window));
        }
    }
}

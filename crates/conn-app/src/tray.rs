//! The icon beside the clock, with Open, ALL OFF and Quit.

use std::sync::OnceLock;

use futures::channel::mpsc::UnboundedSender;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, IDI_APPLICATION, LoadIconW, MF_SEPARATOR, MF_STRING, MSG,
    RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_LBUTTONUP,
    WM_RBUTTONUP, WNDCLASSW,
};
use windows::core::{PCWSTR, w};

use crate::worker::{Event, Tray};

const ICON_MESSAGE: u32 = WM_APP + 1;
const OPEN: usize = 1;
const ALL_OFF: usize = 2;
const QUIT: usize = 3;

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
    // Explorer restarted, so the icon has to be put back.
    if TASKBAR_CREATED.get() == Some(&message) {
        add(window);
    }
    // SAFETY: the arguments are passed on as they came.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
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
        if let Ok(window) =
            windows::Win32::UI::WindowsAndMessaging::FindWindowW(w!("ConnTray"), w!("Conn tray"))
        {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data(window));
        }
    }
}

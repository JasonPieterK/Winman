//! Small Windows calls the window needs.

use std::io::Write;
use std::path::Path;

use windows::Win32::Foundation::{
    COLORREF, CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, RECT, SYSTEMTIME,
};
use windows::Win32::Globalization::{
    DATE_SHORTDATE, GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, GetUserDefaultLocaleName,
    LOCALE_SDECIMAL, TIME_NOSECONDS,
};
use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, GetMonitorInfoW,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, SetProcessWorkingSetSize,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, HWND_NOTOPMOST,
    HWND_TOPMOST, IDYES, IsIconic, IsWindowVisible, LWA_ALPHA, MB_DEFBUTTON2, MB_ICONQUESTION,
    MB_OK, MB_YESNO, MessageBoxW, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, HSTRING, PCWSTR, w};

/// Whether Windows' "Transparency effects" setting is on. Without it there is
/// no blur, and a see-through window would be hard to read.
pub fn transparency_on() -> bool {
    let mut value = 1u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the value and its size live for the whole call.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    // A missing value is Windows' own default, which is on.
    read.is_err() || value != 0
}

/// Ask Windows to run a program as administrator. False if you said no.
pub fn run_as_admin(program: &Path, args: &str) -> bool {
    let program = HSTRING::from(program.as_os_str());
    // SAFETY: every string lives for the whole call.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            &program,
            &HSTRING::from(args),
            None,
            SW_SHOWNORMAL,
        )
    };
    result.0 as usize > 32
}

/// Save what the screen shows where the Conn window is, as a BMP file.
pub fn capture_window(path: &Path) -> std::io::Result<()> {
    let fail = || std::io::Error::last_os_error();
    // SAFETY: plain lookups with constant strings.
    let window = unsafe { FindWindowW(None, w!("Conn")) }.map_err(|_| fail())?;
    let mut rect = RECT::default();
    // SAFETY: the window handle was just found.
    unsafe {
        let _ = SetForegroundWindow(window);
        GetWindowRect(window, &mut rect).map_err(|_| fail())?;
    }
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: every object made here is released below, and `pixels` holds
    // `height` rows of 32-bit pixels.
    let rows = unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(memory, bitmap.into());
        let copied = BitBlt(
            memory,
            0,
            0,
            width,
            height,
            Some(screen),
            rect.left,
            rect.top,
            SRCCOPY | CAPTUREBLT,
        );
        SelectObject(memory, old);
        let rows = GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        if copied.is_err() { 0 } else { rows }
    };
    if rows == 0 {
        return Err(fail());
    }
    let mut file = std::fs::File::create(path)?;
    let size = 54 + pixels.len() as u32;
    file.write_all(b"BM")?;
    file.write_all(&size.to_le_bytes())?;
    file.write_all(&[0; 4])?;
    file.write_all(&54u32.to_le_bytes())?;
    file.write_all(&40u32.to_le_bytes())?;
    file.write_all(&width.to_le_bytes())?;
    file.write_all(&height.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&32u16.to_le_bytes())?;
    file.write_all(&[0; 24])?;
    file.write_all(&pixels)
}

/// The windows titled "Conn", with the process that owns each.
fn conn_windows() -> Vec<(HWND, u32)> {
    unsafe extern "system" fn found(window: HWND, list: LPARAM) -> BOOL {
        let mut title = [0u16; 8];
        // SAFETY: the buffer is as long as the slice says.
        let length = unsafe { GetWindowTextW(window, &mut title) };
        if String::from_utf16_lossy(&title[..length.max(0) as usize]) == "Conn" {
            let mut pid = 0;
            // SAFETY: `pid` is a valid output.
            unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
            // SAFETY: the pointer is the list passed to `EnumWindows` below,
            // which outlives the call.
            unsafe { &mut *(list.0 as *mut Vec<(HWND, u32)>) }.push((window, pid));
        }
        true.into()
    }
    let mut list: Vec<(HWND, u32)> = Vec::new();
    // SAFETY: the callback only runs during this call.
    let _ = unsafe { EnumWindows(Some(found), LPARAM((&raw mut list) as isize)) };
    list
}

fn own_window() -> Option<HWND> {
    let own = std::process::id();
    conn_windows()
        .into_iter()
        .find(|(_, pid)| *pid == own)
        .map(|(window, _)| window)
}

fn bring_up(window: HWND) {
    // SAFETY: showing a window that may be gone only fails.
    unsafe {
        let shown = if IsIconic(window).as_bool() {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        let _ = ShowWindow(window, shown);
        let _ = SetForegroundWindow(window);
    }
}

/// Show the window again after it was hidden.
pub fn show_window() {
    if let Some(window) = own_window() {
        bring_up(window);
    }
}

/// Show the window, or hide it if it is already in front.
pub fn toggle_window() {
    if let Some(window) = own_window() {
        // SAFETY: only reads about our own window.
        let showing = unsafe { IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() };
        // SAFETY: a plain read.
        if showing && unsafe { GetForegroundWindow() } == window {
            hide_window();
        } else {
            bring_up(window);
        }
    }
}

pub fn hide_window() {
    if let Some(window) = own_window() {
        // SAFETY: as above.
        let _ = unsafe { ShowWindow(window, SW_HIDE) };
        // Hidden, Conn can give back the memory the window was drawn with.
        // SAFETY: only this process's own pages are trimmed.
        let _ = unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
    }
}

/// Make this program's window with this title see-through, and let clicks
/// fall through it. `percent` is how solid it is.
pub fn dress_window(title: &str, percent: u32, through: bool, above: bool) {
    let title = HSTRING::from(title);
    // SAFETY: looks for a window by title.
    let Ok(window) = (unsafe { FindWindowW(None, &title) }) else {
        return;
    };
    let mut pid = 0;
    // SAFETY: `pid` is a valid output.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if pid != std::process::id() {
        return;
    }
    // SAFETY: changes only the look of our own window.
    unsafe {
        let old = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let clear = WS_EX_TRANSPARENT.0 as isize;
        let mut style = old | WS_EX_LAYERED.0 as isize;
        style = if through {
            style | clear
        } else {
            style & !clear
        };
        SetWindowLongPtrW(window, GWL_EXSTYLE, style);
        let alpha = (percent.clamp(20, 100) * 255 / 100) as u8;
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), alpha, LWA_ALPHA);
        let order = if above { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = SetWindowPos(window, Some(order), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    }
}

/// Whether the main window is showing, minimized or hidden in the tray.
pub fn window_state() -> u8 {
    let Some(window) = own_window() else {
        return 0;
    };
    // SAFETY: only reads about our own window.
    unsafe {
        if !IsWindowVisible(window).as_bool() {
            2
        } else {
            u8::from(IsIconic(window).as_bool())
        }
    }
}

/// True when nothing of the main window can be seen: minimized, hidden in the
/// tray, or behind a program that fills its screen, such as a game.
pub fn unseen() -> bool {
    let Some(window) = own_window() else {
        return false;
    };
    // SAFETY: a plain read.
    let front = unsafe { GetForegroundWindow() };
    window_state() != 0 || (front != window && covered(window))
}

/// Whether Windows animates the window as it opens, closes and minimizes.
pub fn set_window_motion(on: bool) {
    if let Some(window) = own_window() {
        let off = BOOL::from(!on);
        // SAFETY: the attribute takes one BOOL of our own window.
        let _ = unsafe {
            DwmSetWindowAttribute(
                window,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&raw const off).cast(),
                size_of::<BOOL>() as u32,
            )
        };
    }
}

pub fn set_on_top(on: bool) {
    if let Some(window) = own_window() {
        let above = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        // SAFETY: only the order of our own window changes.
        let _ = unsafe { SetWindowPos(window, Some(above), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE) };
    }
}

/// A moment's date and time as the PC's region writes them, from the local
/// `YYYY-MM-DD HH:MM:SS`.
pub fn regional(iso: &str) -> Option<(String, String)> {
    let mut parts = iso.split(['-', ' ', ':']).map(str::parse::<u16>);
    let mut next = || parts.next()?.ok();
    let moment = SYSTEMTIME {
        wYear: next()?,
        wMonth: next()?,
        wDay: next()?,
        wHour: next()?,
        wMinute: next()?,
        ..SYSTEMTIME::default()
    };
    let words = |buffer: &[u16], length: i32| {
        (length > 0).then(|| String::from_utf16_lossy(&buffer[..length as usize - 1]))
    };
    let mut date = [0u16; 64];
    // SAFETY: a valid time and a buffer of the length the slice says.
    let length = unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            DATE_SHORTDATE,
            Some(&moment),
            PCWSTR::null(),
            Some(&mut date),
            PCWSTR::null(),
        )
    };
    let date = words(&date, length)?;
    let mut time = [0u16; 64];
    // SAFETY: as above.
    let length = unsafe {
        GetTimeFormatEx(
            PCWSTR::null(),
            TIME_NOSECONDS,
            Some(&moment),
            PCWSTR::null(),
            Some(&mut time),
        )
    };
    Some((date, words(&time, length)?))
}

/// Whether the PC's region writes a comma for the decimal point.
pub fn decimal_comma() -> bool {
    let mut mark = [0u16; 8];
    // SAFETY: the buffer is the length the slice says.
    let length = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SDECIMAL, Some(&mut mark)) };
    length > 1 && mark[0] == u16::from(b',')
}

/// The user's language as Windows names it, such as `id-ID`.
pub fn locale() -> String {
    let mut name = [0u16; 85];
    // SAFETY: the buffer is the size Windows asks for.
    let length = unsafe { GetUserDefaultLocaleName(&mut name) };
    String::from_utf16_lossy(&name[..length.max(1) as usize - 1])
}

/// Above normal priority for this program. Programs it starts stay normal.
pub fn run_ahead() {
    let _ = conn_power::apps::set_class(conn_power::process::this_process(), 3);
}

/// Every taskbar: the main one first, then those on other screens.
pub fn taskbars() -> Vec<HWND> {
    // SAFETY: looks for Windows' own taskbar windows by class.
    let mut found: Vec<HWND> = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }
        .into_iter()
        .collect();
    let mut after = None;
    // SAFETY: as above; `after` is the window found last.
    while let Ok(next) = unsafe { FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) } {
        found.push(next);
        after = Some(next);
        if found.len() > 16 {
            break;
        }
    }
    found
}

fn rect(window: HWND) -> Option<RECT> {
    let mut area = RECT::default();
    // SAFETY: `area` is a valid output.
    unsafe { GetWindowRect(window, &mut area) }.ok()?;
    Some(area)
}

/// True while a program fills the whole screen this window is on, such as a
/// game or a video.
fn covered(bar: HWND) -> bool {
    // SAFETY: plain reads about windows that may be gone, which then fail.
    let front = unsafe { GetForegroundWindow() };
    let mut class = [0u16; 32];
    // SAFETY: the buffer is as long as the slice says.
    let length = unsafe { GetClassNameW(front, &mut class) };
    let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
    if matches!(
        class.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    ) {
        return false;
    }
    let mut screen = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: `screen` has its size set and is a valid output.
    let known = unsafe {
        GetMonitorInfoW(
            MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST),
            &mut screen,
        )
    };
    let full = screen.rcMonitor;
    known.as_bool()
        && rect(front).is_some_and(|r| {
            r.left <= full.left
                && r.top <= full.top
                && r.right >= full.right
                && r.bottom >= full.bottom
        })
}

fn strip_window(index: usize) -> Option<HWND> {
    let title = HSTRING::from(format!("Conn taskbar {index}"));
    let mut after = None;
    // SAFETY: looks for windows by title; only our own process's is used.
    while let Ok(window) = unsafe { FindWindowExW(None, after, None, &title) } {
        let mut pid = 0;
        // SAFETY: `pid` is a valid output.
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid == std::process::id() {
            return Some(window);
        }
        after = Some(window);
    }
    None
}

/// Put strip `index` over its taskbar, or hide it when it has no place there.
pub fn place_strip(index: usize, left: bool, width: f32, height: f32) {
    let Some(window) = strip_window(index) else {
        return;
    };
    let place = taskbars().get(index).and_then(|&bar| {
        let area = rect(bar)?;
        // SAFETY: a plain read.
        let scale = unsafe { GetDpiForWindow(bar) }.max(96) as f32 / 96.0;
        let size = |v: f32| (v * scale).round() as i32;
        let thick = area.bottom - area.top;
        // A taskbar down the side has no room, and a full screen program
        // hides the taskbar, so the strip goes with it.
        if thick > area.right - area.left || covered(bar) {
            return None;
        }
        let (w, h) = (size(width), size(height).min(thick));
        let x = if left {
            area.left + size(8.0)
        } else {
            // SAFETY: looks for the clock and icons inside this taskbar.
            let tray = unsafe { FindWindowExW(Some(bar), None, w!("TrayNotifyWnd"), None) }
                .ok()
                .and_then(rect);
            tray.map_or(area.right - size(130.0), |t| t.left) - w - size(6.0)
        };
        Some((x, area.top + (thick - h) / 2, w, h))
    });
    // SAFETY: only our own window is moved, styled, shown or hidden.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let wanted = style | (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as isize;
        if style != wanted {
            SetWindowLongPtrW(window, GWL_EXSTYLE, wanted);
        }
        match place {
            Some((x, y, w, h)) => {
                let _ = SetWindowPos(
                    window,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            None => {
                let _ = ShowWindow(window, SW_HIDE);
            }
        }
    }
}

/// True if this is the first Conn. If another is open, show it instead.
/// `wait` is for the restart after an update, where the old one is closing.
pub fn only_one(demo: bool, wait: bool) -> bool {
    let name = if demo {
        w!(r"Local\ConnSampleWindow")
    } else {
        w!(r"Local\ConnWindow")
    };
    for _ in 0..if wait { 50 } else { 1 } {
        // SAFETY: a named mutex; the handle is kept until the process ends.
        let Ok(mutex) = (unsafe { CreateMutexW(None, false, name) }) else {
            return true;
        };
        // SAFETY: reads the error of the call just made.
        if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            return true;
        }
        // SAFETY: opened above, closed once.
        let _ = unsafe { CloseHandle(mutex) };
        if wait {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    let own = std::process::id();
    for (window, pid) in conn_windows() {
        if pid != own {
            bring_up(window);
        }
    }
    false
}

/// Ask a yes or no question before there is a window of our own.
pub fn ask(question: &str) -> bool {
    // SAFETY: both strings live for the whole call.
    let answer = unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(question),
            w!("Conn"),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        )
    };
    answer == IDYES
}

pub fn tell(words: &str) {
    // SAFETY: both strings live for the whole call.
    unsafe { MessageBoxW(None, &HSTRING::from(words), w!("Conn"), MB_OK) };
}

/// Open a folder in File Explorer, or show one file in its folder.
pub fn show_in_explorer(path: &Path) {
    let argument = if path.is_dir() {
        format!("\"{}\"", path.display())
    } else {
        format!("/select,\"{}\"", path.display())
    };
    // SAFETY: both strings live for the whole call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("explorer.exe"),
            &HSTRING::from(argument),
            None,
            SW_SHOWNORMAL,
        )
    };
}

/// Open a web address in the user's own browser.
pub fn open_link(url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    // SAFETY: both strings live for the whole call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
}

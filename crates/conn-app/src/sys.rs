//! Small Windows calls the window needs.

use std::io::Write;
use std::path::Path;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
    SRCCOPY, SelectObject,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowRect, SW_SHOWNORMAL, SetForegroundWindow,
};
use windows::core::{HSTRING, w};

/// Ask Windows to start Conn again as administrator. False if you said no.
pub fn restart_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = HSTRING::from(exe.as_os_str());
    // SAFETY: both strings live for the whole call.
    let result = unsafe { ShellExecuteW(None, w!("runas"), &exe, None, None, SW_SHOWNORMAL) };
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

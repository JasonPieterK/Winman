//! Each program's own icon, so an app looks the same everywhere in Conn.

use std::path::Path;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, HICON, ICONINFO, PrivateExtractIconsW,
};

pub struct Icon {
    pub width: u32,
    pub height: u32,
    /// Blue, green, red, alpha.
    pub bgra: Vec<u8>,
}

pub fn of(exe: &Path) -> Option<Icon> {
    let mut path = [0u16; 260];
    let wide: Vec<u16> = exe.as_os_str().to_string_lossy().encode_utf16().collect();
    path.get_mut(..wide.len())?.copy_from_slice(&wide);
    if wide.len() >= path.len() {
        return None;
    }
    let mut icons = [HICON::default()];
    // SAFETY: the path ends with zero and `icons` has room for one.
    let found = unsafe { PrivateExtractIconsW(&path, 0, 64, 64, Some(&mut icons), None, 0) };
    if found == 0 || found == u32::MAX || icons[0].is_invalid() {
        return None;
    }
    let pixels = pixels(icons[0]);
    // SAFETY: the icon came from the call above and is destroyed once.
    let _ = unsafe { DestroyIcon(icons[0]) };
    pixels
}

fn pixels(icon: HICON) -> Option<Icon> {
    let mut info = ICONINFO::default();
    // SAFETY: the icon is alive and `info` is a valid output.
    unsafe { GetIconInfo(icon, &mut info) }.ok()?;
    let result = (|| {
        let mut bitmap = BITMAP::default();
        let size = size_of::<BITMAP>() as i32;
        // SAFETY: `bitmap` is valid for `size` bytes.
        let read = unsafe {
            GetObjectW(
                info.hbmColor.into(),
                size,
                Some(std::ptr::from_mut(&mut bitmap).cast()),
            )
        };
        if read == 0 || bitmap.bmWidth <= 0 || bitmap.bmHeight <= 0 || bitmap.bmWidth > 256 {
            return None;
        }
        let (width, height) = (bitmap.bmWidth as u32, bitmap.bmHeight as u32);
        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // Negative height asks for the top row first.
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        // SAFETY: a memory context, deleted below.
        let dc = unsafe { CreateCompatibleDC(None) };
        // SAFETY: `bgra` holds `height` rows of 32-bit pixels.
        let rows = unsafe {
            GetDIBits(
                dc,
                info.hbmColor,
                0,
                height,
                Some(bgra.as_mut_ptr().cast()),
                &mut header,
                DIB_RGB_COLORS,
            )
        };
        // SAFETY: the context is ours.
        let _ = unsafe { DeleteDC(dc) };
        if rows == 0 {
            return None;
        }
        // Old icons have no alpha channel.
        if bgra.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            for p in bgra.as_chunks_mut::<4>().0 {
                let [b, g, r, a] = p;
                *a = if (*b, *g, *r) == (0, 0, 0) { 0 } else { 255 };
            }
        }
        Some(Icon {
            width,
            height,
            bgra,
        })
    })();
    // SAFETY: GetIconInfo gave us both bitmaps to delete.
    unsafe {
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
    }
    result
}

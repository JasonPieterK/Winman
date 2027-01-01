//! Opening Conn when Windows is asked for Task Manager, and undoing that.
//!
//! Windows runs the "debugger" named for a program in its place. Conn names a
//! copy of itself under Program Files, which only an administrator can change,
//! so that no other program can swap in its own file there.

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY,
    REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows::core::{PCWSTR, w};

const KEY: PCWSTR =
    w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe");
const NAME: PCWSTR = w!("Debugger");

use conn_core::win::helper::{self, copy_path};

fn command() -> Option<String> {
    Some(format!("\"{}\" --taskmgr", copy_path()?.display()))
}

/// The program Windows runs in Task Manager's place, if any is set.
fn current() -> Option<String> {
    let mut key = HKEY::default();
    // SAFETY: a constant path and a valid output.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            KEY,
            None,
            KEY_QUERY_VALUE | KEY_WOW64_64KEY,
            &mut key,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: the buffer is as long as the size given.
    let status = unsafe {
        RegQueryValueExW(
            key,
            NAME,
            None,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    // SAFETY: opened above, closed once.
    let _ = unsafe { RegCloseKey(key) };
    if status != ERROR_SUCCESS {
        return None;
    }
    let text = &buffer[..(size as usize / 2).min(buffer.len())];
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..end]))
}

pub fn is_on() -> bool {
    current().is_some() && current() == command()
}

fn write(value: Option<&str>) -> Result<(), String> {
    let mut key = HKEY::default();
    // SAFETY: a constant path and a valid output.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            KEY,
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE | KEY_WOW64_64KEY,
            None,
            &mut key,
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return Err("Run Conn as administrator to change this.".to_owned());
    }
    let status = match value {
        Some(value) => {
            let bytes: Vec<u8> = value
                .encode_utf16()
                .chain(Some(0))
                .flat_map(u16::to_le_bytes)
                .collect();
            // SAFETY: the key is open for writing and the bytes are a wide string.
            unsafe { RegSetValueExW(key, NAME, None, REG_SZ, Some(&bytes)) }
        }
        // SAFETY: as above.
        None => unsafe { RegDeleteValueW(key, NAME) },
    };
    // SAFETY: opened above, closed once.
    let _ = unsafe { RegCloseKey(key) };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Windows refused, code {}.", status.0))
    }
}

/// Make Task Manager's shortcuts open Conn.
pub fn replace() -> Result<(), String> {
    if let Some(other) = current()
        && Some(&other) != command().as_ref()
    {
        return Err(format!(
            "Another program already replaces Task Manager: {other}"
        ));
    }
    let (Some(copy), Some(command)) = (copy_path(), command()) else {
        return Err("Windows does not say where Program Files is.".to_owned());
    };
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    // The background service keeps the same copy up to date, and holds it.
    if own != copy && helper::state().is_none() {
        copy.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::copy(&own, &copy).map(drop))
            .map_err(|e| format!("Conn could not be copied to Program Files: {e}"))?;
        // The sensor files, if they came with this copy.
        for extra in crate::install::EXTRAS {
            let _ = std::fs::copy(own.with_file_name(extra), copy.with_file_name(extra));
        }
    }
    write(Some(&command))
}

/// Give Task Manager back. Another program's replacement is left alone.
pub fn restore() -> Result<(), String> {
    if !is_on() {
        return Ok(());
    }
    write(None)?;
    // The copy stays while the background service runs from it.
    if helper::state().is_none()
        && !crate::install::registered()
        && let Some(copy) = copy_path()
    {
        for extra in crate::install::EXTRAS {
            let _ = std::fs::remove_file(copy.with_file_name(extra));
        }
        let _ = std::fs::remove_file(&copy);
        if let Some(folder) = copy.parent() {
            let _ = std::fs::remove_dir(folder);
        }
    }
    Ok(())
}

/// Open the Windows Task Manager this once.
pub fn open_windows_one() -> Result<(), String> {
    let on = is_on();
    if on {
        write(None)?;
    }
    let started = std::process::Command::new("taskmgr.exe").spawn();
    if on {
        // Windows reads the setting while the program starts.
        std::thread::sleep(std::time::Duration::from_secs(2));
        if let Some(command) = command() {
            write(Some(&command))?;
        }
    }
    started.map(drop).map_err(|e| e.to_string())
}

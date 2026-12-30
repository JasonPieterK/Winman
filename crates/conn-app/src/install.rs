//! Putting Conn on this PC for the current user, taking it off again, and
//! starting it at sign in. No administrator rights are needed.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE,
    REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface, PCWSTR, w};

pub const EXTRAS: [&str; 7] = [
    "IntelMSR.bin",
    "AMDFamily17.bin",
    "LpcIO.bin",
    "IntelMCHBAR.bin",
    "SmbusI801.bin",
    "SmbusPIIX4.bin",
    "PawnIO-modules-COPYING.txt",
];
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Conn";

fn variable(name: &str) -> Result<PathBuf, String> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .ok_or_else(|| format!("Windows does not say where {name} is."))
}

fn folder() -> Result<PathBuf, String> {
    Ok(variable("LOCALAPPDATA")?.join(r"Programs\Conn"))
}

fn shortcut() -> Result<PathBuf, String> {
    Ok(variable("APPDATA")?.join(r"Microsoft\Windows\Start Menu\Programs\Conn.lnk"))
}

/// The installed program, if there is one.
pub fn installed() -> Option<PathBuf> {
    let exe = folder().ok()?.join("conn.exe");
    exe.exists().then_some(exe)
}

fn set_text(key: HKEY, name: &str, value: &str) -> Result<(), String> {
    let bytes: Vec<u8> = value
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    // SAFETY: the key is open for writing and the bytes are a wide string.
    let status = unsafe { RegSetValueExW(key, &HSTRING::from(name), None, REG_SZ, Some(&bytes)) };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Windows refused, code {}.", status.0))
    }
}

fn create(path: &str) -> Result<HKEY, String> {
    let mut key = HKEY::default();
    // SAFETY: the path is a valid wide string and `key` a valid output.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(key)
    } else {
        Err(format!("Windows refused, code {}.", status.0))
    }
}

fn close(key: HKEY) {
    // SAFETY: the key was opened by us and is closed once.
    let _ = unsafe { RegCloseKey(key) };
}

pub fn starts_at_sign_in() -> bool {
    let mut key = HKEY::default();
    // SAFETY: constant path and a valid output.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN),
            None,
            KEY_QUERY_VALUE,
            &mut key,
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    // SAFETY: only asks whether the value is there.
    let found = unsafe { RegQueryValueExW(key, w!("Conn"), None, None, None, None) };
    close(key);
    found == ERROR_SUCCESS
}

pub fn set_start_at_sign_in(on: bool) -> Result<(), String> {
    let key = create(RUN)?;
    let result = if on {
        let exe = installed().map_or_else(std::env::current_exe, Ok);
        exe.map_err(|e| e.to_string())
            .and_then(|exe| set_text(key, "Conn", &format!("\"{}\" --tray", exe.display())))
    } else {
        // SAFETY: the key is open for writing.
        let _ = unsafe { RegDeleteValueW(key, w!("Conn")) };
        Ok(())
    };
    close(key);
    result
}

fn link(target: &Path, at: &Path) -> windows::core::Result<()> {
    // SAFETY: COM is started on this thread; a second call only says so. Every
    // string lives for the call it is passed to.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(target.as_os_str()))?;
        shell.SetDescription(w!("Conn"))?;
        shell
            .cast::<IPersistFile>()?
            .Save(&HSTRING::from(at.as_os_str()), true)
    }
}

/// Copy this program into the user's programs, with a Start menu entry and a
/// line in Windows' list of installed apps.
pub fn install() -> Result<(), String> {
    let folder = folder()?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let exe = folder.join("conn.exe");
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    if own != exe {
        std::fs::copy(&own, &exe).map_err(|e| e.to_string())?;
    }
    // The sensor modules and their licence travel with the program.
    if let Some(beside) = own.parent() {
        for name in EXTRAS {
            if beside != folder && beside.join(name).exists() {
                std::fs::copy(beside.join(name), folder.join(name)).map_err(|e| e.to_string())?;
            }
        }
    }
    link(&exe, &shortcut()?).map_err(|e| e.message())?;
    let key = create(UNINSTALL)?;
    let shown = exe.display().to_string();
    let result = [
        ("DisplayName", "Conn".to_owned()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").to_owned()),
        ("Publisher", "Conn".to_owned()),
        ("DisplayIcon", shown.clone()),
        ("InstallLocation", folder.display().to_string()),
        ("UninstallString", format!("\"{shown}\" --uninstall")),
    ]
    .iter()
    .try_for_each(|(name, value)| set_text(key, name, value));
    for name in ["NoModify", "NoRepair"] {
        // SAFETY: the key is open and the value is four bytes.
        unsafe {
            let _ = RegSetValueExW(
                key,
                &HSTRING::from(name),
                None,
                REG_DWORD,
                Some(&1u32.to_le_bytes()),
            );
        }
    }
    close(key);
    result
}

/// Remove the entries, then hand the program file to a copy of ourselves in the
/// temporary folder, since a running program cannot delete itself.
pub fn uninstall(with_data: bool) -> Result<(), String> {
    set_start_at_sign_in(false)?;
    let _ = std::fs::remove_file(shortcut()?);
    // SAFETY: a key of our own with no subkeys.
    let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL)) };
    if with_data {
        let data = variable("LOCALAPPDATA")?.join("Conn");
        if data.is_dir() {
            std::fs::remove_dir_all(data).map_err(|e| e.to_string())?;
        }
    }
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let helper = std::env::temp_dir().join("conn-remove.exe");
    std::fs::copy(&own, &helper).map_err(|e| e.to_string())?;
    std::process::Command::new(helper)
        .arg("--remove")
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// The second half of removing: delete the program and its empty folder.
pub fn remove_program() {
    let Ok(folder) = folder() else {
        return;
    };
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let exe = folder.join("conn.exe");
        if !exe.exists() || std::fs::remove_file(exe).is_ok() {
            break;
        }
    }
    for name in EXTRAS {
        let _ = std::fs::remove_file(folder.join(name));
    }
    let _ = std::fs::remove_dir(folder);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_and_starts_at_sign_in() {
        install().unwrap();
        let exe = installed().unwrap();
        assert!(shortcut().unwrap().exists());
        set_start_at_sign_in(true).unwrap();
        assert!(starts_at_sign_in());
        set_start_at_sign_in(false).unwrap();
        assert!(!starts_at_sign_in());
        std::fs::remove_file(exe).unwrap();
        std::fs::remove_file(shortcut().unwrap()).unwrap();
        // SAFETY: the key this test just made.
        let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL)) };
    }
}

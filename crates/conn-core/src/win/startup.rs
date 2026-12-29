//! Startup entries in the registry and the two Startup folders.
//!
//! Switching one off only writes Windows' own "off" note; the entry stays.

use std::path::PathBuf;

use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY,
    REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, RegCloseKey, RegCreateKeyExW, RegEnumValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::startup::{Item, Place, approval, approved};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by us and is closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn open(root: HKEY, path: &str, access: REG_SAM_FLAGS) -> Option<Key> {
    let mut key = HKEY::default();
    // SAFETY: the path is a valid wide string and `key` a valid output.
    let status = unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, access, &mut key) };
    (status == ERROR_SUCCESS).then_some(Key(key))
}

/// Name and data of each value under a key.
fn values(key: &Key) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut name = vec![0u16; 16384];
    let mut data = vec![0u8; 32768];
    for index in 0.. {
        let mut name_length = name.len() as u32;
        let mut data_length = data.len() as u32;
        // SAFETY: both buffers are as long as the lengths say.
        let status = unsafe {
            RegEnumValueW(
                key.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_length,
                None,
                None,
                Some(data.as_mut_ptr()),
                Some(&mut data_length),
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status == ERROR_SUCCESS {
            found.push((
                String::from_utf16_lossy(&name[..name_length as usize]),
                data[..data_length as usize].to_vec(),
            ));
        }
    }
    found
}

fn text(data: &[u8]) -> String {
    let wide: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .take_while(|c| *c != 0)
        .collect();
    String::from_utf16_lossy(&wide)
}

/// Where Windows keeps the "off" note for entries from a place.
fn note(place: Place) -> (HKEY, String) {
    let (root, tail) = match place {
        Place::UserRun => (HKEY_CURRENT_USER, "Run"),
        Place::MachineRun => (HKEY_LOCAL_MACHINE, "Run"),
        Place::MachineRun32 => (HKEY_LOCAL_MACHINE, "Run32"),
        Place::UserFolder => (HKEY_CURRENT_USER, "StartupFolder"),
        Place::CommonFolder => (HKEY_LOCAL_MACHINE, "StartupFolder"),
    };
    (root, format!(r"{APPROVED}\{tail}"))
}

fn enabled(place: Place, name: &str) -> bool {
    let (root, path) = note(place);
    let Some(key) = open(root, &path, KEY_QUERY_VALUE) else {
        return true;
    };
    let mut data = [0u8; 64];
    let mut length = data.len() as u32;
    // SAFETY: `data` is `length` bytes long.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            &HSTRING::from(name),
            None,
            None,
            Some(data.as_mut_ptr()),
            Some(&mut length),
        )
    };
    approved((status == ERROR_SUCCESS).then(|| &data[..length as usize]))
}

fn folder(variable: &str) -> Option<PathBuf> {
    let base = std::env::var_os(variable)?;
    Some(PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Startup"))
}

pub fn list() -> Vec<Item> {
    let mut items = Vec::new();
    for (root, path, place) in [
        (HKEY_CURRENT_USER, RUN, Place::UserRun),
        (HKEY_LOCAL_MACHINE, RUN, Place::MachineRun),
        (HKEY_LOCAL_MACHINE, RUN32, Place::MachineRun32),
    ] {
        let Some(key) = open(root, path, KEY_QUERY_VALUE) else {
            continue;
        };
        for (name, data) in values(&key) {
            if !name.is_empty() {
                items.push(Item {
                    enabled: enabled(place, &name),
                    command: text(&data),
                    name,
                    place,
                });
            }
        }
    }
    for (variable, place) in [
        ("APPDATA", Place::UserFolder),
        ("ProgramData", Place::CommonFolder),
    ] {
        let Some(Ok(entries)) = folder(variable).map(std::fs::read_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.eq_ignore_ascii_case("desktop.ini") {
                items.push(Item {
                    enabled: enabled(place, &name),
                    command: entry.path().display().to_string(),
                    name,
                    place,
                });
            }
        }
    }
    items.sort_by_key(|i| i.name.to_lowercase());
    items
}

pub fn set_enabled(place: Place, name: &str, on: bool) -> Result<(), String> {
    let (root, path) = note(place);
    let mut key = HKEY::default();
    // SAFETY: the path is a valid wide string and `key` a valid output.
    let status = unsafe {
        RegCreateKeyExW(
            root,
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
    if status != ERROR_SUCCESS {
        return Err(if place.all_users() {
            "Needs administrator rights.".to_owned()
        } else {
            format!("Windows refused, code {}.", status.0)
        });
    }
    let key = Key(key);
    // SAFETY: the value is the 12 bytes Windows expects.
    let status = unsafe {
        RegSetValueExW(
            key.0,
            &HSTRING::from(name),
            None,
            REG_BINARY,
            Some(&approval(on)),
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Windows refused, code {}.", status.0))
    }
}

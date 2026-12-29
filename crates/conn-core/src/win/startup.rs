//! What starts with Windows: the registry, the two Startup folders, scheduled
//! tasks and Store apps.
//!
//! Switching one off only writes Windows' own "off" note; the entry stays.
//! Deleting one saves a copy of what it was first.

use std::io::Write;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_ENUMERATE_SUB_KEYS, KEY_QUERY_VALUE,
    KEY_SET_VALUE, REG_BINARY, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, RegCloseKey,
    RegCreateKeyExW, RegDeleteValueW, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::startup::{Item, Place, approval, approved, program, store_title};
use crate::win::tasks;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

const STORE: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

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
        // Tasks and Store apps keep their own switch, handled before this.
        Place::CommonFolder | Place::Task | Place::Store => (HKEY_LOCAL_MACHINE, "StartupFolder"),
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

/// The names of the keys under a key.
fn keys(key: &Key) -> Vec<String> {
    let mut found = Vec::new();
    let mut name = vec![0u16; 512];
    for index in 0.. {
        let mut length = name.len() as u32;
        // SAFETY: the buffer is as long as `length` says.
        let status = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        found.push(String::from_utf16_lossy(&name[..length as usize]));
    }
    found
}

/// A Store task's state: 0 or 1 off, 2 on, 3 and 4 set by policy.
fn store_state(path: &str) -> Option<u32> {
    let key = open(HKEY_CURRENT_USER, path, KEY_QUERY_VALUE)?;
    let mut data = [0u8; 4];
    let mut length = 4u32;
    // SAFETY: `data` is `length` bytes long.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            &HSTRING::from("State"),
            None,
            None,
            Some(data.as_mut_ptr()),
            Some(&mut length),
        )
    };
    (status == ERROR_SUCCESS && length == 4).then(|| u32::from_le_bytes(data))
}

fn store_apps(items: &mut Vec<Item>) {
    let Some(root) = open(HKEY_CURRENT_USER, STORE, KEY_ENUMERATE_SUB_KEYS) else {
        return;
    };
    for family in keys(&root) {
        let path = format!(r"{STORE}\{family}");
        let Some(app) = open(HKEY_CURRENT_USER, &path, KEY_ENUMERATE_SUB_KEYS) else {
            continue;
        };
        for task in keys(&app) {
            if let Some(state) = store_state(&format!(r"{path}\{task}")) {
                items.push(Item {
                    title: store_title(&family),
                    name: format!(r"{family}\{task}"),
                    command: family.clone(),
                    place: Place::Store,
                    enabled: state == 2 || state == 4,
                    broken: false,
                    locked: state > 2,
                });
            }
        }
    }
}

fn broken(command: &str) -> bool {
    program(command, |name| std::env::var(name).ok()).is_some_and(|p| !Path::new(&p).exists())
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
                    title: name.clone(),
                    name,
                    place,
                    broken: false,
                    locked: false,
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
                    title: name.clone(),
                    name,
                    place,
                    broken: false,
                    locked: false,
                });
            }
        }
    }
    items.extend(tasks::list());
    store_apps(&mut items);
    for item in &mut items {
        item.broken = item.place != Place::Store && broken(&item.command);
    }
    // Windows' own entries, which cannot be changed, go last.
    items.sort_by_key(|i| (i.locked, i.title.to_lowercase()));
    items
}

fn refused(place: Place, code: u32) -> String {
    if place.all_users() {
        "Needs administrator rights.".to_owned()
    } else {
        format!("Windows refused, code {code}.")
    }
}

fn writable(root: HKEY, path: &str, place: Place) -> Result<Key, String> {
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
    if status == ERROR_SUCCESS {
        Ok(Key(key))
    } else {
        Err(refused(place, status.0))
    }
}

pub fn set_enabled(place: Place, name: &str, on: bool) -> Result<(), String> {
    let (root, path, value_name, kind, value) = match place {
        Place::Task => return tasks::set_enabled(name, on),
        Place::Store => {
            let path = format!(r"{STORE}\{name}");
            if store_state(&path).is_none_or(|state| state > 2) {
                return Err("This one is set by your organisation.".to_owned());
            }
            let state: u32 = if on { 2 } else { 1 };
            (
                HKEY_CURRENT_USER,
                path,
                "State",
                REG_DWORD,
                state.to_le_bytes().to_vec(),
            )
        }
        _ => {
            let (root, path) = note(place);
            (root, path, name, REG_BINARY, approval(on).to_vec())
        }
    };
    let key = writable(root, &path, place)?;
    // SAFETY: the value is the bytes Windows expects for this kind.
    let status =
        unsafe { RegSetValueExW(key.0, &HSTRING::from(value_name), None, kind, Some(&value)) };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(refused(place, status.0))
    }
}

fn removed() -> Result<PathBuf, String> {
    let folder = crate::journal::data_dir().join("removed");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    Ok(folder)
}

/// Delete an entry, keeping a copy of what it was.
pub fn delete(place: Place, name: &str) -> Result<(), String> {
    match place {
        Place::Task => tasks::delete(name),
        Place::Store => Err("Uninstall the app to remove this one.".to_owned()),
        Place::UserFolder | Place::CommonFolder => {
            let variable = if place == Place::UserFolder {
                "APPDATA"
            } else {
                "ProgramData"
            };
            // A name is one file in the folder, never a path out of it.
            if name.contains(['\\', '/']) || name == ".." {
                return Err("Not a startup file.".to_owned());
            }
            let from = folder(variable).ok_or("No Startup folder.")?.join(name);
            let to = removed()?.join(name);
            std::fs::copy(&from, &to).map_err(|e| e.to_string())?;
            std::fs::remove_file(&from).map_err(|e| e.to_string())
        }
        Place::UserRun | Place::MachineRun | Place::MachineRun32 => {
            let (root, path) = match place {
                Place::UserRun => (HKEY_CURRENT_USER, RUN),
                Place::MachineRun => (HKEY_LOCAL_MACHINE, RUN),
                _ => (HKEY_LOCAL_MACHINE, RUN32),
            };
            let command = open(root, path, KEY_QUERY_VALUE)
                .and_then(|key| values(&key).into_iter().find(|(n, _)| n == name))
                .map(|(_, data)| text(&data))
                .ok_or("That entry is already gone.")?;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(removed()?.join("startup.txt"))
                .map_err(|e| e.to_string())?;
            writeln!(file, "{}\t{name}\t{command}", place.name()).map_err(|e| e.to_string())?;
            let key = writable(root, path, place)?;
            // SAFETY: the key is open for writing and the name is a wide string.
            let status = unsafe { RegDeleteValueW(key.0, &HSTRING::from(name)) };
            if status == ERROR_SUCCESS {
                Ok(())
            } else {
                Err(refused(place, status.0))
            }
        }
    }
}

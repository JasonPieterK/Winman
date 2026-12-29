//! Which graphics card a program draws with, on PCs that have two. This is
//! Windows' own setting (Settings, Display, Graphics), kept per program file.
//! It applies the next time the program starts.

use std::collections::HashMap;

use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegEnumValueW, RegSetValueExW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

const KEY: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";

/// How many real graphics cards the PC has.
pub fn cards() -> usize {
    // SAFETY: plain factory creation.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return 0;
    };
    let mut count = 0;
    let mut index = 0;
    // SAFETY: the factory is alive; a bad index returns an error.
    while let Ok(card) = unsafe { factory.EnumAdapters1(index) } {
        index += 1;
        // SAFETY: the adapter is alive.
        if let Ok(desc) = unsafe { card.GetDesc1() }
            && desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
        {
            count += 1;
        }
    }
    count
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is open and closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn open() -> Option<Key> {
    let mut key = HKEY::default();
    // SAFETY: the path is a valid wide string and `key` a valid output.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(KEY),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    };
    (status == ERROR_SUCCESS).then_some(Key(key))
}

fn level(data: &[u8]) -> usize {
    let words: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    let text = String::from_utf16_lossy(&words);
    text.split(';')
        .find_map(|part| part.strip_prefix("GpuPreference="))
        .and_then(|v| v.parse().ok())
        .filter(|v| *v <= 2)
        .unwrap_or(0)
}

/// Program path to 1 (power saving) or 2 (high performance).
pub fn read() -> HashMap<String, usize> {
    let mut found = HashMap::new();
    let Some(key) = open() else {
        return found;
    };
    let mut name = vec![0u16; 4096];
    let mut data = vec![0u8; 4096];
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
            let choice = level(&data[..data_length as usize]);
            if choice != 0 {
                let path = String::from_utf16_lossy(&name[..name_length as usize]);
                found.insert(path.to_lowercase(), choice);
            }
        }
    }
    found
}

/// 0 lets Windows decide, 1 saves power, 2 is high performance.
pub fn set(path: &str, choice: usize) -> Result<(), String> {
    let key = open().ok_or("Windows would not open its graphics settings")?;
    let name = HSTRING::from(path);
    let status = if choice == 0 {
        // SAFETY: the key and name are valid.
        let status = unsafe { RegDeleteValueW(key.0, &name) };
        // Nothing to delete is the wanted state too.
        if status.0 == 2 { ERROR_SUCCESS } else { status }
    } else {
        let data: Vec<u8> = format!("GpuPreference={choice};\0")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        // SAFETY: the value is a terminated wide string.
        unsafe { RegSetValueExW(key.0, &name, None, REG_SZ, Some(&data)) }
    };
    (status == ERROR_SUCCESS)
        .then_some(())
        .ok_or_else(|| format!("Windows refused the graphics setting ({})", status.0))
}

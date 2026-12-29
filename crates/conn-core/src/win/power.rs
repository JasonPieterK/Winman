//! Windows power plans: which exist, which is on, and switching.

use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
use windows::Win32::System::Power::{
    ACCESS_SCHEME, PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName,
    PowerSetActiveScheme,
};
use windows::core::GUID;

use crate::power::Plan;

pub fn active() -> Option<u128> {
    let mut found: *mut GUID = std::ptr::null_mut();
    // SAFETY: `found` is a valid output.
    if unsafe { PowerGetActiveScheme(None, &mut found) } != ERROR_SUCCESS || found.is_null() {
        return None;
    }
    // SAFETY: Windows returned one GUID, which is ours to free.
    let id = unsafe { (*found).to_u128() };
    // SAFETY: freed once, with the call the documentation names.
    let _ = unsafe { LocalFree(Some(HLOCAL(found.cast()))) };
    Some(id)
}

fn name(scheme: &GUID) -> Option<String> {
    // u16 keeps the buffer aligned for the wide string.
    let mut buffer = [0u16; 256];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: the buffer is `size` bytes long.
    let status = unsafe {
        PowerReadFriendlyName(
            None,
            Some(scheme),
            None,
            None,
            Some(buffer.as_mut_ptr().cast()),
            &mut size,
        )
    };
    let length = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    (status == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buffer[..length]))
}

pub fn list() -> Vec<Plan> {
    let mut plans = Vec::new();
    for index in 0..64 {
        let mut id = GUID::zeroed();
        let mut size = size_of::<GUID>() as u32;
        // SAFETY: the buffer is one GUID, the size given.
        let status = unsafe {
            PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some((&raw mut id).cast()),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        if let Some(name) = name(&id) {
            plans.push(Plan {
                id: id.to_u128(),
                name,
            });
        }
    }
    plans
}

pub fn set(id: u128) -> Result<(), String> {
    let scheme = GUID::from_u128(id);
    // SAFETY: the GUID lives for the whole call.
    let status = unsafe { PowerSetActiveScheme(None, Some(&scheme)) };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Windows refused, code {}.", status.0))
    }
}

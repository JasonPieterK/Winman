//! Windows power plans: which exist, which is on, and switching.

use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
use windows::Win32::System::Power::{
    ACCESS_SCHEME, PowerEnumerate, PowerGetActiveScheme, PowerReadACValueIndex,
    PowerReadDCValueIndex, PowerReadFriendlyName, PowerSetActiveScheme, PowerWriteACValueIndex,
    PowerWriteDCValueIndex,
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

/// Processor settings, and the highest speed allowed as a percentage.
const PROCESSOR: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
const CEILING: GUID = GUID::from_u128(0xbc5038f7_23e0_4960_96da_33abaf5935ec);
/// Lower than this, a PC is too slow to put anything right.
pub const LOWEST_CEILING: u32 = 30;

/// The processor ceiling of a plan: plugged in, then on battery.
pub fn ceiling(plan: u128) -> Option<(u32, u32)> {
    let scheme = GUID::from_u128(plan);
    let (mut plugged, mut battery) = (0, 0);
    // SAFETY: the GUIDs live for both calls and each writes one number.
    let status = unsafe {
        let first = PowerReadACValueIndex(
            None,
            Some(&scheme),
            Some(&PROCESSOR),
            Some(&CEILING),
            &mut plugged,
        );
        let second = PowerReadDCValueIndex(
            None,
            Some(&scheme),
            Some(&PROCESSOR),
            Some(&CEILING),
            &mut battery,
        );
        (first.0, second)
    };
    (status == (0, 0)).then_some((plugged, battery))
}

/// Set a plan's processor ceiling and have Windows take it up.
pub fn set_ceiling(plan: u128, plugged: u32, battery: u32) -> Result<(), String> {
    let scheme = GUID::from_u128(plan);
    // SAFETY: the GUIDs live for both calls.
    let status = unsafe {
        let first = PowerWriteACValueIndex(
            None,
            &scheme,
            Some(&PROCESSOR),
            Some(&CEILING),
            plugged.min(100),
        );
        let second = PowerWriteDCValueIndex(
            None,
            &scheme,
            Some(&PROCESSOR),
            Some(&CEILING),
            battery.min(100),
        );
        (first.0, second)
    };
    if status != (0, 0) {
        return Err("Windows would not change the processor ceiling.".to_owned());
    }
    // A change to the plan in use only counts once it is taken up again.
    if active() == Some(plan) {
        set(plan)?;
    }
    Ok(())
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

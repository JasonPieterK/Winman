//! The parts that talk to Windows.

pub mod board;
pub mod counters;
pub mod elevate;
pub mod engine;
mod etw;
pub mod facts;
pub mod gpu;
pub mod gpupref;
pub mod handles;
pub mod helper;
pub mod http;
pub mod icon;
pub mod machine;
pub mod net;
pub mod nettrace;
pub mod npu;
pub mod pawn;
pub mod power;
pub mod present;
pub mod procinfo;
pub mod sensors;
pub mod services;
pub mod signature;
pub mod smart;
pub mod startup;
pub mod tasks;
pub mod throttle;
pub mod tools;

/// The file name of a running process, if Windows will say.
pub fn image_name(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: asks only to look; the buffer is `length` long; the handle is
    // closed once.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
    }
    let path = String::from_utf16_lossy(&buffer[..length as usize]);
    path.rsplit('\\').next().map(str::to_owned)
}

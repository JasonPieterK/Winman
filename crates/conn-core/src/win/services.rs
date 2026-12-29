//! Reading and controlling Windows services.

use std::io::Write;
use std::time::{Duration, Instant};

use windows::Win32::System::Services::{
    ChangeServiceConfigW, CloseServiceHandle, ControlService, DeleteService,
    ENUM_SERVICE_STATUS_PROCESSW, EnumServicesStatusExW, OpenSCManagerW, OpenServiceW,
    QUERY_SERVICE_CONFIGW, QueryServiceConfigW, QueryServiceStatusEx, SC_ENUM_PROCESS_INFO,
    SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE, SC_STATUS_PROCESS_INFO,
    SERVICE_AUTO_START, SERVICE_CHANGE_CONFIG, SERVICE_CONTROL_STOP, SERVICE_DEMAND_START,
    SERVICE_DISABLED, SERVICE_ERROR, SERVICE_NO_CHANGE, SERVICE_PAUSED, SERVICE_QUERY_CONFIG,
    SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATE_ALL, SERVICE_STATUS,
    SERVICE_STATUS_PROCESS, SERVICE_STOP, SERVICE_STOPPED, SERVICE_WIN32, StartServiceW,
};
use windows::core::{HSTRING, PCWSTR};

use crate::services::{Action, Service, Start, State, deletable, locked};

/// The right to delete, the same number for every kind of Windows object.
const DELETE: u32 = 0x0001_0000;

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by us and is closed once.
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

fn manager(access: u32) -> Result<Handle, String> {
    // SAFETY: the local machine and the default database.
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access) }
        .map(Handle)
        .map_err(|e| e.message())
}

fn open(manager: &Handle, name: &str, access: u32) -> Result<Handle, String> {
    // SAFETY: the manager is open and the name is a valid wide string.
    unsafe { OpenServiceW(manager.0, &HSTRING::from(name), access) }
        .map(Handle)
        .map_err(|e| e.message())
}

fn state_of(code: u32) -> State {
    if code == SERVICE_RUNNING.0 {
        State::Running
    } else if code == SERVICE_STOPPED.0 {
        State::Stopped
    } else if code == SERVICE_PAUSED.0 {
        State::Paused
    } else {
        State::Changing
    }
}

/// The start type and the command of one service.
fn config(manager: &Handle, name: &str) -> (Start, String) {
    let Ok(service) = open(manager, name, SERVICE_QUERY_CONFIG) else {
        return (Start::Other, String::new());
    };
    // The largest answer Windows gives is 8 KB. u64 keeps it aligned.
    let mut buffer = vec![0u64; 1024];
    let mut needed = 0;
    let config = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    // SAFETY: the buffer holds 8192 bytes.
    if unsafe { QueryServiceConfigW(service.0, Some(config), 8192, &mut needed) }.is_err() {
        return (Start::Other, String::new());
    }
    // SAFETY: Windows filled the struct at the start of the buffer, and its
    // strings point into the same buffer.
    let (start, path) = unsafe {
        (
            (*config).dwStartType,
            (*config).lpBinaryPathName.to_string().unwrap_or_default(),
        )
    };
    let start = if start == SERVICE_AUTO_START {
        Start::Automatic
    } else if start == SERVICE_DEMAND_START {
        Start::Manual
    } else if start == SERVICE_DISABLED {
        Start::Disabled
    } else {
        Start::Other
    };
    (start, path)
}

fn windows_folder() -> String {
    std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned())
}

/// Note what a service was before it goes, so that it can be made again.
fn remember(name: &str, start: Start, path: &str) -> Result<(), String> {
    let folder = crate::journal::data_dir().join("removed");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join("services.txt"))
        .map_err(|e| e.to_string())?;
    writeln!(file, "{name}\t{}\t{path}", start.name()).map_err(|e| e.to_string())
}

/// Every Windows service, by display name.
pub fn list() -> Result<Vec<Service>, String> {
    let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
    let (mut needed, mut count, mut resume) = (0u32, 0u32, 0u32);
    let mut services = Vec::new();
    // 64 KB is the most one call returns, so keep asking until it is done.
    let mut buffer = vec![0u64; 8192];
    loop {
        // SAFETY: the byte view covers the same memory as the aligned buffer.
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), buffer.len() * 8)
        };
        // SAFETY: the manager is open and every output is valid.
        let result = unsafe {
            EnumServicesStatusExW(
                manager.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                Some(bytes),
                &mut needed,
                &mut count,
                Some(&mut resume),
                PCWSTR::null(),
            )
        };
        // "More data" is an error that still fills the buffer.
        if let Err(e) = &result
            && count == 0
        {
            return Err(e.message());
        }
        // SAFETY: Windows wrote `count` entries at the start of the buffer.
        let entries = unsafe {
            std::slice::from_raw_parts(
                buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            )
        };
        for entry in entries {
            // SAFETY: both strings point into the buffer and end with zero.
            let (name, display) = unsafe {
                (
                    entry.lpServiceName.to_string().unwrap_or_default(),
                    entry.lpDisplayName.to_string().unwrap_or_default(),
                )
            };
            let (start, path) = config(&manager, &name);
            services.push(Service {
                state: state_of(entry.ServiceStatusProcess.dwCurrentState.0),
                pid: entry.ServiceStatusProcess.dwProcessId,
                start,
                path,
                locked: locked(&name),
                name,
                display,
            });
        }
        if result.is_ok() || resume == 0 {
            break;
        }
    }
    services.sort_by_key(|s| s.display.to_lowercase());
    Ok(services)
}

fn current(service: &Handle) -> Option<State> {
    let mut buffer = [0u8; size_of::<SERVICE_STATUS_PROCESS>()];
    let mut needed = 0;
    // SAFETY: the buffer is the size of the struct this level returns.
    unsafe {
        QueryServiceStatusEx(
            service.0,
            SC_STATUS_PROCESS_INFO,
            Some(&mut buffer),
            &mut needed,
        )
    }
    .ok()?;
    // SAFETY: the bytes are that struct, read without assuming alignment.
    let status = unsafe {
        buffer
            .as_ptr()
            .cast::<SERVICE_STATUS_PROCESS>()
            .read_unaligned()
    };
    Some(state_of(status.dwCurrentState.0))
}

fn stop(service: &Handle) -> Result<(), String> {
    if current(service) == Some(State::Stopped) {
        return Ok(());
    }
    let mut status = SERVICE_STATUS::default();
    // SAFETY: the handle is open and `status` is a valid output.
    unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) }.map_err(|e| e.message())
}

fn start(service: &Handle) -> Result<(), String> {
    // SAFETY: the handle is open; no arguments are passed.
    unsafe { StartServiceW(service.0, None) }.map_err(|e| e.message())
}

/// Do one thing to one service. Locked services are refused here too.
pub fn act(name: &str, action: Action) -> Result<(), String> {
    if locked(name) {
        return Err("Conn does not change this service.".to_owned());
    }
    let manager = manager(SC_MANAGER_CONNECT)?;
    let access = match action {
        Action::Start => SERVICE_START,
        Action::Stop => SERVICE_STOP | SERVICE_QUERY_STATUS,
        Action::Restart => SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS,
        Action::SetStart(_) => SERVICE_CHANGE_CONFIG,
        Action::Delete => DELETE | SERVICE_STOP | SERVICE_QUERY_STATUS,
    };
    // Checked before anything is opened for deleting.
    let found = match action {
        Action::Delete => {
            let found = config(&manager, name);
            if !deletable(name, &found.1, &windows_folder()) {
                return Err("This one belongs to Windows. Conn does not delete it.".to_owned());
            }
            Some(found)
        }
        _ => None,
    };
    let service = open(&manager, name, access)?;
    match action {
        Action::Start => start(&service),
        Action::Stop => stop(&service),
        Action::Restart => {
            stop(&service)?;
            let asked = Instant::now();
            while current(&service) != Some(State::Stopped) {
                if asked.elapsed() > Duration::from_secs(10) {
                    return Err("It did not stop within 10 seconds.".to_owned());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            start(&service)
        }
        Action::Delete => {
            if let Some((start, path)) = &found {
                remember(name, *start, path)?;
            }
            // A service that will not stop is removed at the next restart.
            let _ = stop(&service);
            // SAFETY: the handle was opened with the right to delete.
            unsafe { DeleteService(service.0) }.map_err(|e| e.message())
        }
        Action::SetStart(kind) => {
            let value = match kind {
                Start::Automatic => SERVICE_AUTO_START,
                Start::Manual => SERVICE_DEMAND_START,
                Start::Disabled => SERVICE_DISABLED,
                Start::Other => return Ok(()),
            };
            // SAFETY: "no change" for every field but the start type.
            unsafe {
                ChangeServiceConfigW(
                    service.0,
                    windows::Win32::System::Services::ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                    value,
                    SERVICE_ERROR(SERVICE_NO_CHANGE),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    None,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                )
            }
            .map_err(|e| e.message())
        }
    }
}

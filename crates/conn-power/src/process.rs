//! Per-program controls and readings: priority, loaded memory, GPU order.

use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::time::Duration;

use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_SCHEDULINGPRIORITYCLASS, D3DKMT_SCHEDULINGPRIORITYCLASS_HIGH,
    D3DKMT_SCHEDULINGPRIORITYCLASS_IDLE, D3DKMT_SCHEDULINGPRIORITYCLASS_NORMAL,
    D3DKMTGetProcessSchedulingPriorityClass, D3DKMTSetProcessSchedulingPriorityClass,
};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, GetTokenInformation, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
    SE_INC_WORKING_SET_NAME, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION,
    TOKEN_PRIVILEGES, TOKEN_QUERY, TokenElevation,
};
use windows::Win32::System::Memory::{
    QUOTA_LIMITS_HARDWS_MAX_DISABLE, QUOTA_LIMITS_HARDWS_MAX_ENABLE,
    QUOTA_LIMITS_HARDWS_MIN_DISABLE, QUOTA_LIMITS_HARDWS_MIN_ENABLE, SetProcessWorkingSetSizeEx,
};
use windows::Win32::System::ProcessStatus::{
    EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetPriorityClass, GetProcessTimes, HIGH_PRIORITY_CLASS,
    IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    PROCESS_VM_READ, QueryFullProcessImageNameW, SetPriorityClass, SetThreadPriority,
    THREAD_PRIORITY_HIGHEST, TerminateProcess,
};
use windows::core::{Error, PWSTR, Result};

fn raw(process: BorrowedHandle<'_>) -> HANDLE {
    HANDLE(process.as_raw_handle())
}

/// The priorities Conn's proof test uses. Realtime is left out on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Idle,
    Normal,
    High,
}

pub fn set_priority(process: BorrowedHandle<'_>, priority: Priority) -> Result<()> {
    let class = match priority {
        Priority::Idle => IDLE_PRIORITY_CLASS,
        Priority::Normal => NORMAL_PRIORITY_CLASS,
        Priority::High => HIGH_PRIORITY_CLASS,
    };
    // SAFETY: the handle is alive.
    unsafe { SetPriorityClass(raw(process), class) }
}

pub fn priority(process: BorrowedHandle<'_>) -> Option<Priority> {
    // SAFETY: the handle is alive.
    let class = unsafe { GetPriorityClass(raw(process)) };
    [
        (IDLE_PRIORITY_CLASS.0, Priority::Idle),
        (NORMAL_PRIORITY_CLASS.0, Priority::Normal),
        (HIGH_PRIORITY_CLASS.0, Priority::High),
    ]
    .into_iter()
    .find_map(|(c, p)| (c == class).then_some(p))
}

/// Let the calling thread run ahead of ordinary busy programs.
pub fn raise_this_thread() -> Result<()> {
    // SAFETY: the pseudo handle of the current thread is always valid.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) }
}

pub fn this_process() -> BorrowedHandle<'static> {
    // SAFETY: the pseudo handle of the current process is always valid.
    unsafe { BorrowedHandle::borrow_raw(GetCurrentProcess().0) }
}

/// End one program at once. Unsaved work in it is lost.
pub fn end(process: BorrowedHandle<'_>) -> Result<()> {
    // SAFETY: the handle is alive.
    unsafe { TerminateProcess(raw(process), 1) }
}

/// Total processor time the program has used.
pub fn cpu_time(process: BorrowedHandle<'_>) -> Result<Duration> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: the handle is alive and the four outputs are valid.
    unsafe {
        GetProcessTimes(
            raw(process),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    }?;
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // One tick is 100 nanoseconds.
    Ok(Duration::from_nanos((ticks(kernel) + ticks(user)) * 100))
}

/// Bytes of the program's memory that are in RAM right now.
pub fn loaded_memory(process: BorrowedHandle<'_>) -> Result<usize> {
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS>()).expect("small struct");
    // SAFETY: `counters` is valid for `size` bytes.
    unsafe { GetProcessMemoryInfo(raw(process), &mut counters, size) }?;
    Ok(counters.WorkingSetSize)
}

const MIB: usize = 1024 * 1024;

/// Keep at most this much of the program in RAM. It gets slower, not broken.
pub fn cap_loaded_memory(process: BorrowedHandle<'_>, max: usize) -> Result<()> {
    let flags = QUOTA_LIMITS_HARDWS_MAX_ENABLE | QUOTA_LIMITS_HARDWS_MIN_DISABLE;
    // SAFETY: the handle is alive.
    unsafe { SetProcessWorkingSetSizeEx(raw(process), MIB, max, flags) }
}

/// Ask Windows to keep at least this much of the program in RAM.
pub fn keep_loaded(process: BorrowedHandle<'_>, min: usize) -> Result<()> {
    let flags = QUOTA_LIMITS_HARDWS_MIN_ENABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE;
    // SAFETY: the handle is alive.
    unsafe { SetProcessWorkingSetSizeEx(raw(process), min, min + 512 * MIB, flags) }
}

/// Remove both loaded-memory limits.
pub fn release_loaded_memory(process: BorrowedHandle<'_>) -> Result<()> {
    let flags = QUOTA_LIMITS_HARDWS_MIN_DISABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE;
    // SAFETY: the handle is alive. 50 and 345 pages are the Windows defaults.
    unsafe { SetProcessWorkingSetSizeEx(raw(process), 50 * 4096, 345 * 4096, flags) }
}

/// Push the program's memory out of RAM once, as memory pressure would.
pub fn trim_memory(process: BorrowedHandle<'_>) -> Result<()> {
    // SAFETY: the handle is alive.
    unsafe { EmptyWorkingSet(raw(process)) }
}

/// Order on a busy GPU. It gives no share and has no effect on an idle GPU.
pub fn set_gpu_priority(process: BorrowedHandle<'_>, priority: Priority) -> Result<()> {
    let class = gpu_class(priority);
    // SAFETY: the handle is alive.
    unsafe { D3DKMTSetProcessSchedulingPriorityClass(raw(process), class) }.ok()
}

pub fn gpu_priority_is(process: BorrowedHandle<'_>, priority: Priority) -> bool {
    let mut class = D3DKMT_SCHEDULINGPRIORITYCLASS::default();
    // SAFETY: the handle is alive and `class` is a valid output.
    let status = unsafe { D3DKMTGetProcessSchedulingPriorityClass(raw(process), &mut class) };
    status.is_ok() && class == gpu_class(priority)
}

fn gpu_class(priority: Priority) -> D3DKMT_SCHEDULINGPRIORITYCLASS {
    match priority {
        Priority::Idle => D3DKMT_SCHEDULINGPRIORITYCLASS_IDLE,
        Priority::Normal => D3DKMT_SCHEDULINGPRIORITYCLASS_NORMAL,
        Priority::High => D3DKMT_SCHEDULINGPRIORITYCLASS_HIGH,
    }
}

/// Open a running copy of this same program, and refuse anything else.
///
/// Stage 1 must never touch a system process or a game, so it can only
/// reach programs that run from its own file.
pub fn open_own(pid: u32) -> Result<OwnedHandle> {
    let access = PROCESS_QUERY_INFORMATION
        | PROCESS_SET_INFORMATION
        | PROCESS_SET_QUOTA
        | PROCESS_TERMINATE
        | PROCESS_VM_READ;
    // SAFETY: plain call; the result is checked.
    let handle = unsafe { OpenProcess(access, false, pid) }?;
    // SAFETY: the handle was just opened and nothing else owns it.
    let owned = unsafe { OwnedHandle::from_raw_handle(handle.0) };

    let mut buffer = [0u16; 1024];
    let mut length = 1024u32;
    // SAFETY: `buffer` holds `length` characters.
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }?;
    let image = String::from_utf16_lossy(&buffer[..length as usize]);
    let ours = std::env::current_exe()
        .map_err(|_| Error::from_thread())?
        .canonicalize()
        .map_err(|_| Error::from_thread())?;
    match Path::new(&image).canonicalize() {
        Ok(path) if path == ours => Ok(owned),
        _ => Err(Error::new(
            windows::Win32::Foundation::E_ACCESSDENIED,
            "not a test program of ours",
        )),
    }
}

fn own_token() -> Option<HANDLE> {
    let mut token = HANDLE::default();
    // SAFETY: `token` is a valid output.
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
    }
    .ok()
    .map(|()| token)
}

/// Is this program running as administrator?
pub fn is_elevated() -> bool {
    let Some(token) = own_token() else {
        return false;
    };
    let mut elevation = TOKEN_ELEVATION::default();
    let mut length = 0;
    let size = u32::try_from(size_of::<TOKEN_ELEVATION>()).expect("small struct");
    // SAFETY: `elevation` is valid for `size` bytes and the token is open.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some(std::ptr::from_mut(&mut elevation).cast()),
            size,
            &mut length,
        )
    }
    .is_ok();
    // SAFETY: we opened the token above.
    let _ = unsafe { CloseHandle(token) };
    ok && elevation.TokenIsElevated != 0
}

/// Every user has this right, but it starts switched off.
pub fn enable_working_set_privilege() -> Result<()> {
    let Some(token) = own_token() else {
        return Err(Error::from_thread());
    };
    let mut luid = LUID::default();
    // SAFETY: the name is a constant wide string and `luid` is a valid output.
    let result = unsafe { LookupPrivilegeValueW(None, SE_INC_WORKING_SET_NAME, &mut luid) }
        .and_then(|()| {
            let privileges = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            // SAFETY: the token is open and `privileges` holds one entry.
            unsafe { AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None) }
        });
    // SAFETY: we opened the token above.
    let _ = unsafe { CloseHandle(token) };
    result
}

/// Installed RAM in bytes.
pub fn total_ram() -> u64 {
    let mut status = MEMORYSTATUSEX {
        dwLength: u32::try_from(size_of::<MEMORYSTATUSEX>()).expect("small struct"),
        ..Default::default()
    };
    // SAFETY: `dwLength` is set as the call requires.
    match unsafe { GlobalMemoryStatusEx(&mut status) } {
        Ok(()) => status.ullTotalPhys,
        Err(_) => 0,
    }
}

//! Per-program controls and readings: priority, loaded memory, GPU order.

use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::time::Duration;

use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_SCHEDULINGPRIORITYCLASS, D3DKMT_SCHEDULINGPRIORITYCLASS_HIGH,
    D3DKMT_SCHEDULINGPRIORITYCLASS_IDLE, D3DKMT_SCHEDULINGPRIORITYCLASS_NORMAL,
    D3DKMTGetProcessSchedulingPriorityClass, D3DKMTSetProcessSchedulingPriorityClass,
};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, LUID, NTSTATUS};
use windows::Win32::Security::{
    AdjustTokenPrivileges, GetTokenInformation, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
    SE_INC_BASE_PRIORITY_NAME, SE_INC_WORKING_SET_NAME, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION, TOKEN_PRIVILEGES, TOKEN_QUERY, TokenElevation,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{
    GetProcessWorkingSetSizeEx, QUOTA_LIMITS_HARDWS_MAX_DISABLE, QUOTA_LIMITS_HARDWS_MAX_ENABLE,
    QUOTA_LIMITS_HARDWS_MIN_DISABLE, QUOTA_LIMITS_HARDWS_MIN_ENABLE, SetProcessWorkingSetSizeEx,
};
use windows::Win32::System::ProcessStatus::{
    EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetPriorityClass, GetProcessTimes, HIGH_PRIORITY_CLASS,
    IDLE_PRIORITY_CLASS, MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_NORMAL,
    MEMORY_PRIORITY_VERY_LOW, NORMAL_PRIORITY_CLASS, OpenProcess, OpenProcessToken,
    PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SET_QUOTA,
    PROCESS_TERMINATE, PROCESS_VM_READ, ProcessMemoryPriority, QueryFullProcessImageNameW,
    SetPriorityClass, SetProcessInformation, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    TerminateProcess,
};
use windows::core::{Error, PCWSTR, PWSTR, Result, s, w};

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

/// Stop or continue every thread of a program. Windows has no documented call
/// for this; `NtSuspendProcess` in ntdll is what common tools use.
pub fn set_paused(process: BorrowedHandle<'_>, paused: bool) -> Result<()> {
    // SAFETY: ntdll is loaded in every process.
    let ntdll = unsafe { GetModuleHandleW(w!("ntdll.dll")) }?;
    let name = if paused {
        s!("NtSuspendProcess")
    } else {
        s!("NtResumeProcess")
    };
    // SAFETY: the module handle is valid.
    let entry = unsafe { GetProcAddress(ntdll, name) }.ok_or_else(Error::from_thread)?;
    // SAFETY: both exports take one process handle and return a status.
    let call: unsafe extern "system" fn(HANDLE) -> NTSTATUS = unsafe { std::mem::transmute(entry) };
    // SAFETY: the handle is alive.
    unsafe { call(raw(process)) }.ok()
}

/// Which pages Windows takes first when RAM runs short. `true` puts this
/// program's memory at the front of that line.
pub fn give_up_memory_first(process: BorrowedHandle<'_>, first: bool) -> Result<()> {
    let info = MEMORY_PRIORITY_INFORMATION {
        MemoryPriority: if first {
            MEMORY_PRIORITY_VERY_LOW
        } else {
            MEMORY_PRIORITY_NORMAL
        },
    };
    let size = u32::try_from(size_of::<MEMORY_PRIORITY_INFORMATION>()).expect("small struct");
    // SAFETY: `info` is the struct this class expects and `size` is its size.
    unsafe {
        SetProcessInformation(
            raw(process),
            ProcessMemoryPriority,
            std::ptr::from_ref(&info).cast(),
            size,
        )
    }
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

/// Set the least and the most of the program that Windows keeps in RAM.
/// `None` leaves that side free.
pub fn set_loaded(
    process: BorrowedHandle<'_>,
    min: Option<usize>,
    max: Option<usize>,
) -> Result<()> {
    let floor = if min.is_some() {
        QUOTA_LIMITS_HARDWS_MIN_ENABLE
    } else {
        QUOTA_LIMITS_HARDWS_MIN_DISABLE
    };
    let roof = if max.is_some() {
        QUOTA_LIMITS_HARDWS_MAX_ENABLE
    } else {
        QUOTA_LIMITS_HARDWS_MAX_DISABLE
    };
    // The least may not pass the most.
    let least = max.map_or_else(
        || min.unwrap_or(MIB),
        |m| min.unwrap_or_else(|| MIB.min(m / 2)).min(m),
    );
    let most = max.unwrap_or(least + 512 * MIB);
    // SAFETY: the handle is alive.
    unsafe { SetProcessWorkingSetSizeEx(raw(process), least, most, floor | roof) }
}

/// The least of the program Windows now promises to keep in RAM, when it
/// holds that promise firmly.
pub fn kept_memory(process: BorrowedHandle<'_>) -> Result<Option<usize>> {
    let (mut least, mut most, mut flags) = (0usize, 0usize, 0u32);
    // SAFETY: the handle is alive and all three are valid outputs.
    unsafe { GetProcessWorkingSetSizeEx(raw(process), &mut least, &mut most, &mut flags) }.ok()?;
    Ok((flags & QUOTA_LIMITS_HARDWS_MIN_ENABLE.0 != 0).then_some(least))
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
    enable(SE_INC_WORKING_SET_NAME)
}

/// Windows asks for this right before it gives a program High GPU priority.
/// Administrators have it, switched off; without it this does nothing.
pub fn enable_priority_privilege() -> Result<()> {
    enable(SE_INC_BASE_PRIORITY_NAME)
}

fn enable(name: PCWSTR) -> Result<()> {
    let Some(token) = own_token() else {
        return Err(Error::from_thread());
    };
    let mut luid = LUID::default();
    // SAFETY: the name is a constant wide string and `luid` is a valid output.
    let result = unsafe { LookupPrivilegeValueW(None, name, &mut luid) }.and_then(|()| {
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

/// RAM that is free for use now, and how much more Windows can promise to
/// programs (RAM plus page file), both in bytes.
pub fn free_memory() -> (u64, u64) {
    let status = memory_status();
    (status.ullAvailPhys, status.ullAvailPageFile)
}

/// Installed RAM in bytes.
pub fn total_ram() -> u64 {
    memory_status().ullTotalPhys
}

/// All zero if Windows does not answer.
fn memory_status() -> MEMORYSTATUSEX {
    let mut status = MEMORYSTATUSEX {
        dwLength: u32::try_from(size_of::<MEMORYSTATUSEX>()).expect("small struct"),
        ..Default::default()
    };
    // SAFETY: `dwLength` is set as the call requires.
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() {
        return MEMORYSTATUSEX::default();
    }
    status
}

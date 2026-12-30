//! Controls for other programs: the app's side of `process`.
//!
//! Every function takes a handle from [`open`], which asks only for the rights
//! it needs. Windows refuses protected programs on its own.

use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_SCHEDULINGPRIORITYCLASS, D3DKMTGetProcessSchedulingPriorityClass,
    D3DKMTSetProcessSchedulingPriorityClass,
};
use windows::Win32::Foundation::{FILETIME, HANDLE, NTSTATUS, STILL_ACTIVE};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::SystemInformation::{
    GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
};
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetExitCodeProcess, GetPriorityClass,
    GetProcessAffinityMask, GetProcessDefaultCpuSets, GetProcessInformation, GetProcessTimes,
    HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, IsProcessCritical, NORMAL_PRIORITY_CLASS,
    OpenProcess, PROCESS_CREATION_FLAGS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SET_QUOTA,
    PROCESS_SUSPEND_RESUME, PROCESS_TERMINATE, PROCESS_VM_READ, ProcessPowerThrottling,
    REALTIME_PRIORITY_CLASS, SetPriorityClass, SetProcessAffinityMask, SetProcessDefaultCpuSets,
    SetProcessInformation,
};
use windows::core::{BOOL, Error, Result, s, w};

fn raw(process: BorrowedHandle<'_>) -> HANDLE {
    HANDLE(process.as_raw_handle())
}

/// Processor time a program has used in all, in 100 nanosecond steps.
pub fn cpu_time(process: BorrowedHandle<'_>) -> Option<u64> {
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: the handle is alive and the four outputs are valid.
    unsafe { GetProcessTimes(raw(process), created, exited, kernel, user) }.ok()?;
    let ticks = |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Some(ticks(kernel) + ticks(user))
}

/// Whether the program has exited. Windows refuses changes to one that has.
pub fn has_ended(process: BorrowedHandle<'_>) -> bool {
    let mut code = 0;
    // SAFETY: the handle is alive and the output is valid.
    let asked = unsafe { GetExitCodeProcess(raw(process), &mut code) };
    asked.is_ok() && code != STILL_ACTIVE.0 as u32
}

/// Open a program to change its limits.
pub fn open(pid: u32) -> Result<OwnedHandle> {
    let full = PROCESS_QUERY_LIMITED_INFORMATION
        | PROCESS_SET_INFORMATION
        | PROCESS_SET_QUOTA
        | PROCESS_TERMINATE
        | PROCESS_SUSPEND_RESUME
        | PROCESS_VM_READ;
    // SAFETY: plain call; the result is checked.
    let handle = unsafe { OpenProcess(full, false, pid) }?;
    // SAFETY: the handle was just opened and nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

/// When the program started, as Windows counts it. A process id is reused, so
/// the pair of id and start time names one program.
pub fn started_at(process: BorrowedHandle<'_>) -> Option<u64> {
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
    }
    .ok()?;
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// Windows stops the whole PC if a critical program ends.
pub fn is_critical(process: BorrowedHandle<'_>) -> bool {
    let mut critical = BOOL(0);
    // SAFETY: the handle is alive and `critical` is a valid output.
    let ok = unsafe { IsProcessCritical(raw(process), &mut critical) }.is_ok();
    !ok || critical.as_bool()
}

/// The six Windows priority classes, lowest first.
pub const CLASSES: [PROCESS_CREATION_FLAGS; 6] = [
    IDLE_PRIORITY_CLASS,
    BELOW_NORMAL_PRIORITY_CLASS,
    NORMAL_PRIORITY_CLASS,
    ABOVE_NORMAL_PRIORITY_CLASS,
    HIGH_PRIORITY_CLASS,
    REALTIME_PRIORITY_CLASS,
];

/// `level` indexes [`CLASSES`].
pub fn set_class(process: BorrowedHandle<'_>, level: usize) -> Result<()> {
    let class = CLASSES[level.min(CLASSES.len() - 1)];
    // SAFETY: the handle is alive.
    unsafe { SetPriorityClass(raw(process), class) }
}

pub fn class(process: BorrowedHandle<'_>) -> Option<usize> {
    // SAFETY: the handle is alive.
    let class = unsafe { GetPriorityClass(raw(process)) };
    CLASSES.iter().position(|c| c.0 == class)
}

/// Whether core choices are made with CPU Sets, which Windows treats as a
/// preference, instead of affinity, which it enforces.
static SOFT_CORES: AtomicBool = AtomicBool::new(false);

/// Choose how cores are picked. Lift every core limit before changing it, so
/// each is taken off the same way it was put on.
pub fn use_cpu_sets(on: bool) {
    SOFT_CORES.store(on, Ordering::Relaxed);
}

/// Windows' id for each logical processor of the first group.
fn set_ids() -> Vec<(u8, u32)> {
    let mut length = 0u32;
    // SAFETY: the first call only asks for the size.
    let _ = unsafe { GetSystemCpuSetInformation(None, 0, &mut length, None, None) };
    // u64 keeps the records aligned.
    let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
    // SAFETY: the buffer is at least `length` bytes.
    let read = unsafe {
        GetSystemCpuSetInformation(
            Some(buffer.as_mut_ptr().cast()),
            length,
            &mut length,
            None,
            None,
        )
    };
    let mut found = Vec::new();
    if !read.as_bool() {
        return found;
    }
    let mut at = 0usize;
    while at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= length as usize {
        // SAFETY: Windows wrote whole records, each saying its own size.
        let record = unsafe {
            &*buffer
                .as_ptr()
                .cast::<u8>()
                .add(at)
                .cast::<SYSTEM_CPU_SET_INFORMATION>()
        };
        // SAFETY: the only kind of record there is fills this part.
        let set = unsafe { &record.Anonymous.CpuSet };
        if set.Group == 0 && set.LogicalProcessorIndex < 64 {
            found.push((set.LogicalProcessorIndex, set.Id));
        }
        if record.Size == 0 {
            break;
        }
        at += record.Size as usize;
    }
    found
}

/// The cores the program may run on, one bit each, and the PC's.
pub fn affinity(process: BorrowedHandle<'_>) -> Option<(usize, usize)> {
    let (mut own, mut system) = (0usize, 0usize);
    // SAFETY: the handle is alive and both outputs are valid.
    unsafe { GetProcessAffinityMask(raw(process), &mut own, &mut system) }.ok()?;
    if !SOFT_CORES.load(Ordering::Relaxed) {
        return Some((own, system));
    }
    let mut ids = [0u32; 64];
    let mut count = 0u32;
    // SAFETY: the handle is alive and the outputs are valid.
    let read = unsafe { GetProcessDefaultCpuSets(raw(process), Some(&mut ids), &mut count) };
    if !read.as_bool() || count == 0 {
        // No preference set: every core the program is allowed.
        return Some((own, system));
    }
    let chosen = &ids[..(count as usize).min(ids.len())];
    let mask = set_ids()
        .iter()
        .filter(|(_, id)| chosen.contains(id))
        .fold(0usize, |mask, (core, _)| mask | (1usize << core));
    Some((mask, system))
}

/// Take away any CPU Sets preference.
pub fn clear_cpu_sets(process: BorrowedHandle<'_>) -> Result<()> {
    // SAFETY: the handle is alive; no list means no preference.
    unsafe { SetProcessDefaultCpuSets(raw(process), None) }.ok()
}

pub fn set_affinity(process: BorrowedHandle<'_>, mask: usize) -> Result<()> {
    if !SOFT_CORES.load(Ordering::Relaxed) {
        // SAFETY: the handle is alive.
        return unsafe { SetProcessAffinityMask(raw(process), mask) };
    }
    let all = set_ids();
    let chosen: Vec<u32> = all
        .iter()
        .filter(|(core, _)| mask >> core & 1 == 1)
        .map(|(_, id)| *id)
        .collect();
    // Every core is the same as no preference.
    if chosen.len() == all.len() || chosen.is_empty() {
        return clear_cpu_sets(process);
    }
    // SAFETY: the handle is alive and the list lives for the call.
    unsafe { SetProcessDefaultCpuSets(raw(process), Some(&chosen)) }.ok()
}

fn throttling(on: bool) -> PROCESS_POWER_THROTTLING_STATE {
    PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if on {
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        },
    }
}

const THROTTLING_SIZE: u32 = size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;

/// Efficiency mode: slower, cheaper cores and clock.
pub fn set_efficiency(process: BorrowedHandle<'_>, on: bool) -> Result<()> {
    let state = throttling(on);
    // SAFETY: `state` is the struct this class expects, with its size.
    unsafe {
        SetProcessInformation(
            raw(process),
            ProcessPowerThrottling,
            std::ptr::from_ref(&state).cast(),
            THROTTLING_SIZE,
        )
    }
}

pub fn efficiency(process: BorrowedHandle<'_>) -> bool {
    let mut state = throttling(false);
    // SAFETY: `state` is valid for `THROTTLING_SIZE` bytes.
    let ok = unsafe {
        GetProcessInformation(
            raw(process),
            ProcessPowerThrottling,
            std::ptr::from_mut(&mut state).cast(),
            THROTTLING_SIZE,
        )
    }
    .is_ok();
    ok && state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0
}

// Disk priority has no documented call for another program. Common tools use
// this ntdll class; 1 is low and 2 is normal.
const PROCESS_IO_PRIORITY: u32 = 33;
pub const IO_LOW: u32 = 1;
pub const IO_NORMAL: u32 = 2;

fn ntdll(name: windows::core::PCSTR) -> Result<unsafe extern "system" fn() -> isize> {
    // SAFETY: ntdll is loaded in every process.
    let module = unsafe { GetModuleHandleW(w!("ntdll.dll")) }?;
    // SAFETY: the module handle is valid.
    unsafe { GetProcAddress(module, name) }.ok_or_else(Error::from_thread)
}

pub fn set_io_priority(process: BorrowedHandle<'_>, level: u32) -> Result<()> {
    type Set = unsafe extern "system" fn(HANDLE, u32, *const c_void, u32) -> NTSTATUS;
    // SAFETY: the export has this signature.
    let call: Set = unsafe { std::mem::transmute(ntdll(s!("NtSetInformationProcess"))?) };
    // SAFETY: the handle is alive and the value is four bytes.
    unsafe {
        call(
            raw(process),
            PROCESS_IO_PRIORITY,
            std::ptr::from_ref(&level).cast(),
            4,
        )
    }
    .ok()
}

pub fn io_priority(process: BorrowedHandle<'_>) -> Option<u32> {
    type Query = unsafe extern "system" fn(HANDLE, u32, *mut c_void, u32, *mut u32) -> NTSTATUS;
    // SAFETY: the export has this signature.
    let call: Query = unsafe { std::mem::transmute(ntdll(s!("NtQueryInformationProcess")).ok()?) };
    let mut level = 0u32;
    // SAFETY: the handle is alive and `level` is four bytes.
    let status = unsafe {
        call(
            raw(process),
            PROCESS_IO_PRIORITY,
            std::ptr::from_mut(&mut level).cast(),
            4,
            std::ptr::null_mut(),
        )
    };
    status.is_ok().then_some(level)
}

/// Order on a busy graphics card: 0 is last, 2 is normal, 4 is first.
pub fn gpu_class(process: BorrowedHandle<'_>) -> Option<i32> {
    let mut class = D3DKMT_SCHEDULINGPRIORITYCLASS::default();
    // SAFETY: the handle is alive and `class` is a valid output.
    let status = unsafe { D3DKMTGetProcessSchedulingPriorityClass(raw(process), &mut class) };
    status.is_ok().then_some(class.0)
}

pub fn set_gpu_class(process: BorrowedHandle<'_>, class: i32) -> Result<()> {
    // SAFETY: the handle is alive.
    unsafe {
        D3DKMTSetProcessSchedulingPriorityClass(raw(process), D3DKMT_SCHEDULINGPRIORITYCLASS(class))
    }
    .ok()
}

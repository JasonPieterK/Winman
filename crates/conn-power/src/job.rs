//! Windows job objects: CPU cap, memory cap and upload cap.

use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};

use windows::Win32::Foundation::{CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_CPU_RATE_CONTROL,
    JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    JOB_OBJECT_NET_RATE_CONTROL_ENABLE, JOB_OBJECT_NET_RATE_CONTROL_FLAGS,
    JOB_OBJECT_NET_RATE_CONTROL_MAX_BANDWIDTH, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOBOBJECT_NET_RATE_CONTROL_INFORMATION, JOBOBJECTINFOCLASS, JobObjectCpuRateControlInformation,
    JobObjectExtendedLimitInformation, JobObjectNetRateControlInformation, OpenJobObjectW,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE};
use windows::core::{BOOL, HSTRING, Result};

const JOB_OBJECT_ALL_ACCESS: u32 = 0x001F_003F;

/// A group of programs that share limits.
///
/// Windows never lets a program leave a job, so a limit is lifted, not left.
/// The limits stay while any handle to the job or any program in it is alive.
pub struct Job(OwnedHandle);

impl Job {
    /// Create a job. A name lets a later run of Conn open the same job.
    pub fn create(name: Option<&str>) -> Result<Self> {
        let name = name.map(HSTRING::from);
        // SAFETY: the name is a valid wide string or null for the whole call.
        let handle = unsafe {
            match &name {
                Some(n) => CreateJobObjectW(None, n),
                None => CreateJobObjectW(None, windows::core::PCWSTR::null()),
            }
        }?;
        Ok(Self::own(handle))
    }

    pub fn open(name: &str) -> Result<Self> {
        // SAFETY: the name is a valid wide string for the whole call.
        let handle = unsafe { OpenJobObjectW(JOB_OBJECT_ALL_ACCESS, false, &HSTRING::from(name)) }?;
        Ok(Self::own(handle))
    }

    fn own(handle: HANDLE) -> Self {
        // SAFETY: the handle was just returned to us and nothing else owns it.
        Self(unsafe { OwnedHandle::from_raw_handle(handle.0) })
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }

    pub fn assign(&self, process: BorrowedHandle<'_>) -> Result<()> {
        // SAFETY: both handles are alive for the whole call.
        unsafe { AssignProcessToJobObject(self.handle(), HANDLE(process.as_raw_handle())) }
    }

    /// Leave a handle to this job inside a program in it, so that its name can
    /// still be opened after Conn closes. A refusal is not an error.
    pub fn keep_in(&self, pid: u32) {
        // SAFETY: plain calls on a handle this function opens and closes; the
        // new handle belongs to the other program and dies with it.
        unsafe {
            let Ok(process) = OpenProcess(PROCESS_DUP_HANDLE, false, pid) else {
                return;
            };
            let mut there = HANDLE::default();
            let _ = DuplicateHandle(
                GetCurrentProcess(),
                self.handle(),
                process,
                &mut there,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            );
            let _ = CloseHandle(process);
        }
    }

    /// Whether a program is already in any job.
    pub fn holds_any(process: BorrowedHandle<'_>) -> bool {
        let mut inside = BOOL::default();
        // SAFETY: the handle is alive and `inside` is a valid output.
        unsafe { IsProcessInJob(HANDLE(process.as_raw_handle()), None, &mut inside) }.is_ok()
            && inside.as_bool()
    }

    fn set<T>(&self, class: JOBOBJECTINFOCLASS, value: &T) -> Result<()> {
        let size = u32::try_from(size_of::<T>()).expect("job structs are small");
        // SAFETY: `value` is the struct that `class` expects and `size` is its size.
        unsafe {
            SetInformationJobObject(
                self.handle(),
                class,
                std::ptr::from_ref(value).cast::<c_void>(),
                size,
            )
        }
    }

    /// False only when Windows says nothing of this kind is set. Lifting a cap
    /// that was never set is an error to Windows, and is none to Conn.
    fn is_set<T: Default>(&self, class: JOBOBJECTINFOCLASS, flags: fn(&T) -> u32) -> bool {
        let mut info = T::default();
        let size = u32::try_from(size_of::<T>()).expect("job structs are small");
        // SAFETY: `info` is the struct that `class` fills and `size` is its size.
        let read = unsafe {
            QueryInformationJobObject(
                Some(self.handle()),
                class,
                (&raw mut info).cast(),
                size,
                None,
            )
        };
        read.is_err() || flags(&info) != 0
    }

    /// Hard cap on CPU time, as a share of the whole PC. `None` lifts it.
    pub fn cpu_cap(&self, percent: Option<u32>) -> Result<()> {
        if percent.is_none()
            && !self.is_set(
                JobObjectCpuRateControlInformation,
                |i: &JOBOBJECT_CPU_RATE_CONTROL_INFORMATION| i.ControlFlags.0,
            )
        {
            return Ok(());
        }
        let info = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
            ControlFlags: percent.map_or(JOB_OBJECT_CPU_RATE_CONTROL(0), |_| {
                JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP
            }),
            Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 {
                // Windows counts in hundredths of a percent.
                CpuRate: percent.map_or(0, |p| p.clamp(1, 100) * 100),
            },
        };
        self.set(JobObjectCpuRateControlInformation, &info)
    }

    /// Most memory each program in the job may reserve for itself. `None` lifts it.
    pub fn memory_cap(&self, bytes: Option<usize>) -> Result<()> {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        if let Some(limit) = bytes {
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            info.ProcessMemoryLimit = limit;
        }
        self.set(JobObjectExtendedLimitInformation, &info)
    }

    /// Most memory all programs in the job may reserve together. `None` lifts
    /// it. What they already hold stays.
    pub fn group_memory_cap(&self, bytes: Option<usize>) -> Result<()> {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        if let Some(limit) = bytes {
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_JOB_MEMORY;
            info.JobMemoryLimit = limit;
        }
        self.set(JobObjectExtendedLimitInformation, &info)
    }

    /// Cap on outgoing network bytes per second. `None` lifts it.
    pub fn upload_cap(&self, bytes_per_second: Option<u64>) -> Result<()> {
        if bytes_per_second.is_none()
            && !self.is_set(
                JobObjectNetRateControlInformation,
                |i: &JOBOBJECT_NET_RATE_CONTROL_INFORMATION| i.ControlFlags.0 as u32,
            )
        {
            return Ok(());
        }
        let info = JOBOBJECT_NET_RATE_CONTROL_INFORMATION {
            // Windows reads 0 as no cap at all, so one byte stands for nothing.
            MaxBandwidth: bytes_per_second.map_or(0, |b| b.max(1)),
            ControlFlags: bytes_per_second.map_or(JOB_OBJECT_NET_RATE_CONTROL_FLAGS(0), |_| {
                JOB_OBJECT_NET_RATE_CONTROL_ENABLE | JOB_OBJECT_NET_RATE_CONTROL_MAX_BANDWIDTH
            }),
            DscpTag: 0,
        };
        self.set(JobObjectNetRateControlInformation, &info)
    }

    /// Lift every limit. Returns the ones Windows refused to lift.
    pub fn release_all(&self) -> Vec<String> {
        [
            ("CPU cap", self.cpu_cap(None)),
            ("memory cap", self.memory_cap(None)),
            ("upload cap", self.upload_cap(None)),
        ]
        .into_iter()
        .filter_map(|(what, r)| r.err().map(|e| format!("{what}: {}", e.message())))
        .collect()
    }

    /// End every program in the job. Unsaved work in them is lost.
    pub fn terminate(&self) -> Result<()> {
        // SAFETY: the job handle is alive.
        unsafe { TerminateJobObject(self.handle(), 1) }
    }
}

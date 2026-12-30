//! More of the Performance page's readings: memory totals, kernel time, core
//! types, battery, disk activity and drive health.

use std::collections::HashMap;

use windows::Win32::Foundation::{CloseHandle, FILETIME, GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::IOCTL_STORAGE_QUERY_PROPERTY;
use windows::Win32::System::Performance::{
    PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhOpenQueryW,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, RelationProcessorCore,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::{HSTRING, PCWSTR, w};

use crate::detail::{Battery, Memory};
use crate::health::{self, Health};

pub fn memory() -> Option<Memory> {
    let mut info = PERFORMANCE_INFORMATION::default();
    // SAFETY: the output is the size given.
    unsafe { GetPerformanceInfo(&mut info, size_of::<PERFORMANCE_INFORMATION>() as u32) }.ok()?;
    let bytes = |pages: usize| pages as u64 * info.PageSize as u64;
    Some(Memory {
        commit_used: bytes(info.CommitTotal),
        commit_limit: bytes(info.CommitLimit),
        commit_peak: bytes(info.CommitPeak),
        cached: bytes(info.SystemCache),
        paged_pool: bytes(info.KernelPaged),
        nonpaged_pool: bytes(info.KernelNonpaged),
        handles: info.HandleCount,
        threads: info.ThreadCount,
    })
}

pub fn battery() -> Option<Battery> {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: a valid output.
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    // Flag 128 is "no battery", 255 percent is "unknown".
    if status.BatteryFlag & 128 != 0 || status.BatteryLifePercent > 100 {
        return None;
    }
    Some(Battery {
        percent: status.BatteryLifePercent,
        plugged_in: status.ACLineStatus == 1,
        seconds_left: (status.BatteryLifeTime != u32::MAX).then_some(status.BatteryLifeTime),
    })
}

/// The share of the last interval spent in the kernel, between two calls.
#[derive(Default)]
pub struct Kernel {
    before: Option<(u64, u64, u64)>,
    busy: Option<(u64, u64, u64)>,
}

/// Idle, kernel and user time of all processors together.
fn system_times() -> Option<(u64, u64, u64)> {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: three valid outputs.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Some((ticks(idle), ticks(kernel), ticks(user)))
}

impl Kernel {
    /// The share of the last interval any processor was busy.
    pub fn busy(&mut self) -> Option<f32> {
        let now = system_times()?;
        let before = self.busy.replace(now)?;
        let total = (now.1 - before.1) + (now.2 - before.2);
        let idle = now.0 - before.0;
        (total > 0).then(|| (total.saturating_sub(idle) as f32 / total as f32 * 100.0).min(100.0))
    }

    pub fn read(&mut self) -> Option<f32> {
        let now = system_times()?;
        let before = self.before.replace(now)?;
        // Windows counts idle time as kernel time too.
        let total = (now.1 - before.1) + (now.2 - before.2);
        let busy_kernel = (now.1 - before.1).saturating_sub(now.0 - before.0);
        (total > 0).then(|| (busy_kernel as f32 / total as f32 * 100.0).clamp(0.0, 100.0))
    }
}

/// Each physical core's performance class and the logical processors on it,
/// in the first group of 64.
fn physical_cores() -> Vec<(u8, usize)> {
    let mut size = 0;
    // SAFETY: the first call only asks for the size.
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, None, &mut size) };
    // u64 keeps the records aligned.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: the buffer is at least `size` bytes.
    if unsafe {
        GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            Some(buffer.as_mut_ptr().cast()),
            &mut size,
        )
    }
    .is_err()
    {
        return Vec::new();
    }
    let mut cores = Vec::new();
    let mut at = 0usize;
    while at < size as usize {
        // SAFETY: Windows wrote whole records, each saying its own size.
        let record = unsafe {
            &*buffer
                .as_ptr()
                .cast::<u8>()
                .add(at)
                .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>()
        };
        // SAFETY: the relation asked for fills the processor part.
        let core = unsafe { &record.Anonymous.Processor };
        cores.push((core.EfficiencyClass, core.GroupMask[0].Mask));
        at += record.Size as usize;
        if record.Size == 0 {
            break;
        }
    }
    cores
}

/// The logical processor to ask about each physical core: its first one.
pub fn core_threads() -> Vec<usize> {
    physical_cores()
        .iter()
        .map(|c| c.1 & c.1.wrapping_neg())
        .collect()
}

/// For each logical processor, whether it is an efficiency core. Empty when
/// every core is the same.
pub fn efficiency_cores() -> Vec<bool> {
    let cores = physical_cores();
    let best = cores.iter().map(|c| c.0).max().unwrap_or(0);
    if cores.iter().all(|c| c.0 == best) {
        return Vec::new();
    }
    let mut threads = vec![false; 64];
    let mut highest = 0;
    for (class, mask) in cores {
        for (i, thread) in threads.iter_mut().enumerate() {
            if mask >> i & 1 == 1 {
                *thread = class < best;
                highest = highest.max(i + 1);
            }
        }
    }
    threads.truncate(highest);
    threads
}

/// The processor's power draw and idle states, as Windows counts them.
pub struct Power {
    query: PDH_HQUERY,
    meter: Option<PDH_HCOUNTER>,
    states: [Option<PDH_HCOUNTER>; 3],
}

// SAFETY: the handles are only used by the thread that owns this value at the time.
unsafe impl Send for Power {}

impl Power {
    pub fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: `query` is a valid output.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let add = |path: PCWSTR| {
            let mut counter = PDH_HCOUNTER::default();
            // SAFETY: the query is open and the path is a constant wide string.
            (unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) } == 0).then_some(counter)
        };
        let power = Self {
            query,
            // Only PCs with a power meter have this one.
            meter: add(w!(r"\Energy Meter(*)\Power")),
            states: [
                add(w!(r"\Processor Information(_Total)\% C1 Time")),
                add(w!(r"\Processor Information(_Total)\% C2 Time")),
                add(w!(r"\Processor Information(_Total)\% C3 Time")),
            ],
        };
        // Rates need a first collection to count from.
        // SAFETY: the query is open.
        unsafe { PdhCollectQueryData(query) };
        Some(power)
    }

    /// Watts of the processor packages, and percent in C1, C2 and C3.
    pub fn read(&mut self) -> (Option<f32>, Option<[f32; 3]>) {
        // SAFETY: the query is open.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return (None, None);
        }
        let watts = self.meter.and_then(super::gpu::values).and_then(|found| {
            // The meter counts milliwatts. "_PKG" is a whole processor.
            let packages: Vec<f64> = found
                .iter()
                .filter(|(name, _)| name.to_ascii_uppercase().ends_with("_PKG"))
                .map(|(_, v)| *v)
                .collect();
            (!packages.is_empty()).then(|| (packages.iter().sum::<f64>() / 1000.0) as f32)
        });
        let state = |i: usize| {
            self.states[i]
                .and_then(super::gpu::values)
                .and_then(|v| v.first().map(|(_, share)| share.clamp(0.0, 100.0) as f32))
        };
        let states = match (state(0), state(1), state(2)) {
            (Some(a), Some(b), Some(c)) => Some([a, b, c]),
            _ => None,
        };
        (watts, states)
    }
}

impl Drop for Power {
    fn drop(&mut self) {
        // SAFETY: the query is open and closed once.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// What Windows' memory lists hold: the parts of memory that are not in use
/// by anything running.
pub struct Lists {
    query: PDH_HQUERY,
    modified: PDH_HCOUNTER,
    standby: [PDH_HCOUNTER; 3],
    free: PDH_HCOUNTER,
}

// SAFETY: the handles are only used by the thread that owns this value at the time.
unsafe impl Send for Lists {}

impl Lists {
    pub fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: `query` is a valid output.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let add = |path: PCWSTR| {
            let mut counter = PDH_HCOUNTER::default();
            // SAFETY: the query is open and the path is a constant wide string.
            (unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) } == 0).then_some(counter)
        };
        let found = (|| {
            Some(Self {
                query,
                modified: add(w!(r"\Memory\Modified Page List Bytes"))?,
                standby: [
                    add(w!(r"\Memory\Standby Cache Normal Priority Bytes"))?,
                    add(w!(r"\Memory\Standby Cache Reserve Bytes"))?,
                    add(w!(r"\Memory\Standby Cache Core Bytes"))?,
                ],
                free: add(w!(r"\Memory\Free & Zero Page List Bytes"))?,
            })
        })();
        if found.is_none() {
            // SAFETY: opened above, not kept.
            unsafe { PdhCloseQuery(query) };
        }
        found
    }

    /// Bytes modified, standing by and free.
    pub fn read(&mut self) -> Option<(u64, u64, u64)> {
        // SAFETY: the query is open.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        let one = |counter| {
            super::gpu::values(counter)
                .and_then(|v| v.first().map(|(_, bytes)| bytes.max(0.0) as u64))
        };
        let standby = self.standby.iter().map(|&c| one(c)).sum::<Option<u64>>()?;
        Some((one(self.modified)?, standby, one(self.free)?))
    }
}

impl Drop for Lists {
    fn drop(&mut self) {
        // SAFETY: the query is open and closed once.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// Bytes each second to and from all disks together.
pub struct Total {
    query: PDH_HQUERY,
    bytes: PDH_HCOUNTER,
}

// SAFETY: the handles are only used by the thread that owns this value at the time.
unsafe impl Send for Total {}

impl Total {
    pub fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: `query` is a valid output.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut bytes = PDH_HCOUNTER::default();
        // SAFETY: the query is open and the path is a constant wide string.
        let added = unsafe {
            let added = PdhAddEnglishCounterW(
                query,
                w!(r"\PhysicalDisk(_Total)\Disk Bytes/sec"),
                0,
                &mut bytes,
            );
            PdhCollectQueryData(query);
            added
        };
        let total = Self { query, bytes };
        (added == 0).then_some(total)
    }

    pub fn read(&mut self) -> u64 {
        // SAFETY: the query is open.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return 0;
        }
        super::gpu::values(self.bytes)
            .into_iter()
            .flatten()
            .map(|(_, v)| v.max(0.0) as u64)
            .sum()
    }
}

impl Drop for Total {
    fn drop(&mut self) {
        // SAFETY: the query is open and closed once.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// How busy each disk is and how long it takes to answer.
pub struct Activity {
    query: PDH_HQUERY,
    idle: PDH_HCOUNTER,
    wait: PDH_HCOUNTER,
}

// SAFETY: the handles are only used by the thread that owns this value at the time.
unsafe impl Send for Activity {}

impl Activity {
    pub fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: `query` is a valid output.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut idle = PDH_HCOUNTER::default();
        let mut wait = PDH_HCOUNTER::default();
        // SAFETY: the query is open and the paths are constant wide strings.
        let added = unsafe {
            PdhAddEnglishCounterW(query, w!(r"\PhysicalDisk(*)\% Idle Time"), 0, &mut idle)
                | PdhAddEnglishCounterW(
                    query,
                    w!(r"\PhysicalDisk(*)\Avg. Disk sec/Transfer"),
                    0,
                    &mut wait,
                )
        };
        // Rates need a first collection to count from.
        // SAFETY: the query is open.
        unsafe { PdhCollectQueryData(query) };
        let activity = Self { query, idle, wait };
        (added == 0).then_some(activity)
    }

    /// Percent busy and milliseconds per request, by drive letter.
    pub fn read(&mut self) -> HashMap<char, (f32, f32)> {
        let mut found = HashMap::new();
        // SAFETY: the query is open.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return found;
        }
        let Some(idle) = super::gpu::values(self.idle) else {
            return found;
        };
        let wait: HashMap<String, f64> = super::gpu::values(self.wait)
            .into_iter()
            .flatten()
            .collect();
        for (name, idle) in idle {
            let busy = (100.0 - idle as f32).clamp(0.0, 100.0);
            let milliseconds = wait.get(&name).map_or(0.0, |s| *s as f32 * 1000.0);
            // An instance is named "0 C: D:".
            for part in name.split_whitespace() {
                if let Some(letter) = part.strip_suffix(':').and_then(|p| p.chars().next()) {
                    found.insert(letter.to_ascii_uppercase(), (busy, milliseconds));
                }
            }
        }
        found
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        // SAFETY: the query is open and closed once.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// The question for a drive's health log, laid out as Windows wants it.
#[repr(C)]
#[derive(Default)]
struct Ask {
    property: u32,
    query: u32,
    protocol: u32,
    data_type: u32,
    value: u32,
    sub_value: u32,
    data_offset: u32,
    data_length: u32,
    fixed_return: u32,
    sub_value_2: u32,
    sub_value_3: u32,
    sub_value_4: u32,
}

/// The health of the NVMe drive behind a drive such as `C:\`. Other kinds of
/// drive, and some PCs without administrator rights, give `None`.
pub fn drive_health(mount: &str) -> Option<Health> {
    nvme_health(mount).or_else(|| super::smart::read(mount))
}

fn nvme_health(mount: &str) -> Option<Health> {
    let letter = mount.chars().next().filter(char::is_ascii_alphabetic)?;
    let path = HSTRING::from(format!(r"\\.\{letter}:"));
    let open = |access: u32| {
        // SAFETY: the path lives for the call.
        unsafe {
            CreateFileW(
                &path,
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .ok()
    };
    [0, GENERIC_READ.0 | GENERIC_WRITE.0]
        .into_iter()
        .find_map(|access| {
            let handle = open(access)?;
            // Device property 50, NVMe, log page, page 2.
            let ask = Ask {
                property: 50,
                protocol: 3,
                data_type: 2,
                value: 2,
                data_offset: 40,
                data_length: 512,
                ..Ask::default()
            };
            // u64 keeps the answer aligned.
            let mut answer = [0u64; 80];
            let mut written = 0;
            // SAFETY: both buffers are as long as the sizes given.
            let result = unsafe {
                DeviceIoControl(
                    handle,
                    IOCTL_STORAGE_QUERY_PROPERTY,
                    Some((&raw const ask).cast()),
                    size_of::<Ask>() as u32,
                    Some(answer.as_mut_ptr().cast()),
                    size_of_val(&answer) as u32,
                    Some(&mut written),
                    None,
                )
            };
            // SAFETY: the handle was opened above and is closed once.
            let _ = unsafe { CloseHandle(handle) };
            result.ok()?;
            // SAFETY: the array read as its own bytes.
            let bytes = unsafe {
                std::slice::from_raw_parts(answer.as_ptr().cast::<u8>(), size_of_val(&answer))
            };
            // The answer is an 8 byte header, the 40 byte question, then the log.
            health::parse(bytes.get(48..48 + 512)?)
        })
}

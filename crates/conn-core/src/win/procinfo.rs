//! Reading the facts the Processes page shows, with no rights beyond the
//! user's own. What Windows will not tell stays empty.

use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::io::BorrowedHandle;

use conn_power::apps;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM};
use windows::Win32::Security::{
    GetTokenInformation, LookupAccountSidW, PSID, SID_NAME_USE, TOKEN_ELEVATION, TOKEN_QUERY,
    TOKEN_USER, TokenElevation, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::SystemInformation::IMAGE_FILE_MACHINE;
use windows::Win32::System::Threading::{
    GetPriorityClass, GetProcessHandleCount, GetProcessInformation, GetProcessIoCounters,
    GetProcessTimes, IO_COUNTERS, IsWow64Process2, MEMORY_PRIORITY_INFORMATION, OpenProcess,
    OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION, ProcessMemoryPriority,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow,
    IsWindowVisible,
};
use windows::core::{BOOL, HSTRING, PWSTR, w};

use crate::procs::Info;
use crate::win::signature::Signed;

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: opened by us, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The first visible titled windows of each process.
const WINDOWS: usize = 12;

/// Parent and thread count of every process.
fn snapshot() -> HashMap<u32, (u32, u32)> {
    let mut found = HashMap::new();
    // SAFETY: a snapshot of the process list, closed when `Owned` drops.
    let Ok(handle) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return found;
    };
    let handle = Owned(handle);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: the entry is the size it says.
    let mut more = unsafe { Process32FirstW(handle.0, &mut entry) }.is_ok();
    while more {
        found.insert(
            entry.th32ProcessID,
            (entry.th32ParentProcessID, entry.cntThreads),
        );
        // SAFETY: as above.
        more = unsafe { Process32NextW(handle.0, &mut entry) }.is_ok();
    }
    found
}

/// The titles of each process's visible windows, and whether one of them has
/// stopped answering.
fn titles() -> HashMap<u32, (Vec<String>, bool)> {
    unsafe extern "system" fn found(window: HWND, list: LPARAM) -> BOOL {
        // SAFETY: the window was just listed; outputs are valid locals.
        unsafe {
            if IsWindowVisible(window).as_bool() {
                let mut title = [0u16; 256];
                let length = GetWindowTextW(window, &mut title);
                let mut pid = 0;
                GetWindowThreadProcessId(window, Some(&mut pid));
                // A Store app's window belongs to a shared frame program; the
                // app itself owns the window inside it.
                if let Ok(inner) =
                    FindWindowExW(Some(window), None, w!("Windows.UI.Core.CoreWindow"), None)
                {
                    let mut inside = 0;
                    GetWindowThreadProcessId(inner, Some(&mut inside));
                    if inside != 0 {
                        pid = inside;
                    }
                }
                if length > 0 {
                    // The pointer is the map passed to `EnumWindows` below.
                    let list = &mut *(list.0 as *mut HashMap<u32, (Vec<String>, bool)>);
                    let found = list.entry(pid).or_default();
                    if found.0.len() < WINDOWS {
                        found
                            .0
                            .push(String::from_utf16_lossy(&title[..length as usize]));
                    }
                    found.1 |= IsHungAppWindow(window).as_bool();
                }
            }
        }
        true.into()
    }
    let mut list: HashMap<u32, (Vec<String>, bool)> = HashMap::new();
    // SAFETY: the callback only runs during this call.
    let _ = unsafe { EnumWindows(Some(found), LPARAM((&raw mut list) as isize)) };
    list
}

/// Description, company and version from a program file.
#[derive(Clone, Default)]
struct About {
    description: String,
    company: String,
    version: String,
}

fn about(path: &str) -> About {
    let mut result = About::default();
    let path = HSTRING::from(path);
    // SAFETY: the path lives for both calls and the buffer is the asked size.
    let data = unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 || size > 1 << 20 {
            return result;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(&path, None, size, data.as_mut_ptr().cast()).is_err() {
            return result;
        }
        data
    };
    let query = |key: &HSTRING| -> Option<(*const u8, u32)> {
        let mut value: *mut c_void = std::ptr::null_mut();
        let mut length = 0;
        // SAFETY: `data` is a whole version block and outlives the pointer.
        let ok = unsafe { VerQueryValueW(data.as_ptr().cast(), key, &mut value, &mut length) };
        (ok.as_bool() && !value.is_null()).then_some((value.cast::<u8>().cast_const(), length))
    };
    // The language the strings are in.
    let language = query(&HSTRING::from(r"\VarFileInfo\Translation"))
        .filter(|(_, length)| *length >= 4)
        .map(|(p, _)| {
            // SAFETY: at least one pair of 16-bit numbers is there.
            let pair = unsafe { p.cast::<[u16; 2]>().read_unaligned() };
            format!("{:04x}{:04x}", pair[0], pair[1])
        })
        .unwrap_or_else(|| "040904b0".to_owned());
    let string = |name: &str| {
        let key = HSTRING::from(format!(r"\StringFileInfo\{language}\{name}"));
        query(&key)
            .map(|(p, length)| {
                // SAFETY: a string value of `length` 16-bit units.
                let wide = unsafe { std::slice::from_raw_parts(p.cast::<u16>(), length as usize) };
                String::from_utf16_lossy(wide)
                    .trim_end_matches('\0')
                    .trim()
                    .to_owned()
            })
            .unwrap_or_default()
    };
    result.description = string("FileDescription");
    result.company = string("CompanyName");
    result.version = string("FileVersion");
    result
}

fn architecture(process: HANDLE) -> &'static str {
    let mut process_machine = IMAGE_FILE_MACHINE::default();
    let mut native = IMAGE_FILE_MACHINE::default();
    // SAFETY: the handle is open and both outputs are valid.
    if unsafe { IsWow64Process2(process, &mut process_machine, Some(&mut native)) }.is_err() {
        return "";
    }
    // Unknown means it runs as the machine itself does.
    let machine = if process_machine.0 == 0 {
        native.0
    } else {
        process_machine.0
    };
    match machine {
        0x8664 => "x64",
        0xAA64 => "ARM64",
        0x014C => "x86",
        _ => "",
    }
}

fn token_of(process: HANDLE) -> Option<Owned> {
    let mut token = HANDLE::default();
    // SAFETY: the process handle is open and `token` a valid output.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
    Some(Owned(token))
}

fn account(sid: PSID) -> Option<String> {
    let mut name = [0u16; 256];
    let mut domain = [0u16; 256];
    let (mut name_length, mut domain_length) = (256u32, 256u32);
    let mut kind = SID_NAME_USE::default();
    // SAFETY: both buffers are as long as the lengths say.
    unsafe {
        LookupAccountSidW(
            None,
            sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut name_length,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut domain_length,
            &mut kind,
        )
    }
    .ok()?;
    Some(String::from_utf16_lossy(&name[..name_length as usize]))
}

fn user_of(token: &Owned) -> Option<String> {
    // u64 keeps the structure aligned.
    let mut buffer = [0u64; 32];
    let mut needed = 0;
    // SAFETY: the buffer is as long as the size given.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut needed,
        )
    }
    .ok()?;
    // SAFETY: Windows wrote a `TOKEN_USER` whose SID points into the buffer.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    account(user.User.Sid)
}

fn elevated(token: &Owned) -> Option<bool> {
    let mut value = TOKEN_ELEVATION::default();
    let mut needed = 0;
    // SAFETY: the output is the size given.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some((&raw mut value).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut needed,
        )
    }
    .ok()?;
    Some(value.TokenIsElevated != 0)
}

fn priority_name(class: u32) -> &'static str {
    match class {
        0x40 => "Low",
        0x4000 => "Below normal",
        0x20 => "Normal",
        0x8000 => "Above normal",
        0x80 => "High",
        0x100 => "Realtime",
        _ => "",
    }
}

/// What the sampler already knows about a process.
pub struct Known {
    pub pid: u32,
    /// Whether to open the program at all.
    pub look: bool,
    pub started: u64,
    pub path: String,
    pub command: String,
    pub cpu_time: u64,
}

fn io_name(level: u32) -> &'static str {
    match level {
        0 => "Very low",
        1 => "Low",
        2 => "Normal",
        3 => "High",
        _ => "",
    }
}

fn memory_priority(process: HANDLE) -> &'static str {
    let mut level = MEMORY_PRIORITY_INFORMATION::default();
    // SAFETY: the output is the size given.
    let read = unsafe {
        GetProcessInformation(
            process,
            ProcessMemoryPriority,
            (&raw mut level).cast(),
            size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
        )
    };
    if read.is_err() {
        return "";
    }
    match level.MemoryPriority.0 {
        1 => "Very low",
        2 => "Low",
        3 => "Medium",
        4 => "Below normal",
        5 => "Normal",
        _ => "",
    }
}

/// Keeps what does not change, so that each second costs little.
#[derive(Default)]
pub struct Reader {
    /// Thread switches at the last look, and when that was.
    switches: HashMap<(u32, u64), u64>,
    looked: Option<std::time::Instant>,
    signatures: crate::win::signature::Checker,
    about: HashMap<String, About>,
    /// User and elevation, by process id and start time.
    owners: HashMap<(u32, u64), (String, Option<bool>, &'static str)>,
}

impl Reader {
    pub fn read(&mut self, known: Vec<Known>) -> HashMap<u32, Info> {
        let tree = snapshot();
        let mut titles = titles();
        let mut counters = crate::win::counters::all();
        let seconds = self.looked.map_or(0.0, |at| at.elapsed().as_secs_f64());
        self.looked = Some(std::time::Instant::now());
        let mut switches = HashMap::with_capacity(known.len());
        let mut alive = HashMap::with_capacity(known.len());
        let mut result = HashMap::with_capacity(known.len());
        for p in known {
            let (parent, threads) = tree.get(&p.pid).copied().unwrap_or((0, 0));
            let (windows, hung) = titles.remove(&p.pid).unwrap_or_default();
            let mut info = Info {
                pid: p.pid,
                parent,
                threads,
                started: p.started,
                cpu_time: p.cpu_time,
                title: windows.first().cloned().unwrap_or_default(),
                windows,
                counters: counters.remove(&p.pid).unwrap_or_default(),
                hung,
                command: p.command,
                ..Info::default()
            };
            // SAFETY: a valid output.
            let _ = unsafe { ProcessIdToSessionId(p.pid, &mut info.session) };
            // SAFETY: asks only to look.
            let handle = p
                .look
                .then(|| unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p.pid) });
            let key = (p.pid, p.started);
            if seconds > 0.0
                && let Some(before) = self.switches.get(&key)
            {
                let more = info.counters.switches.saturating_sub(*before);
                info.switch_rate = (more as f64 / seconds) as u64;
            }
            switches.insert(key, info.counters.switches);
            if let Some(Ok(handle)) = handle {
                let handle = Owned(handle);
                let (user, raised, arch) = self.owners.get(&key).cloned().unwrap_or_else(|| {
                    let token = token_of(handle.0);
                    (
                        token.as_ref().and_then(user_of).unwrap_or_default(),
                        token.as_ref().and_then(elevated),
                        architecture(handle.0),
                    )
                });
                alive.insert(key, (user.clone(), raised, arch));
                (info.user, info.elevated, info.arch) = (user, raised, arch);
                // SAFETY: the handle stays open while the borrow lives.
                let borrowed = unsafe { BorrowedHandle::borrow_raw(handle.0.0) };
                info.cores = apps::affinity(borrowed).map_or(0, |(own, _)| own.count_ones());
                info.io_priority = apps::io_priority(borrowed).map_or("", |level| io_name(level));
                info.efficiency = apps::efficiency(borrowed);
                info.memory_priority = memory_priority(handle.0);
                // SAFETY: the handle is open and the outputs are the sizes given.
                unsafe {
                    info.priority = priority_name(GetPriorityClass(handle.0));
                    let _ = GetProcessHandleCount(handle.0, &mut info.handles);
                    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
                    if GetProcessMemoryInfo(
                        handle.0,
                        (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
                        size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
                    )
                    .is_ok()
                    {
                        info.private = memory.PrivateUsage as u64;
                        info.peak = memory.PeakWorkingSetSize as u64;
                        info.page_faults = memory.PageFaultCount;
                    }
                    let mut io = IO_COUNTERS::default();
                    if GetProcessIoCounters(handle.0, &mut io).is_ok() {
                        info.read = io.ReadTransferCount;
                        info.written = io.WriteTransferCount;
                    }
                    let mut times = [FILETIME::default(); 4];
                    let [created, ended, kernel, user] = &mut times;
                    if GetProcessTimes(handle.0, created, ended, kernel, user).is_ok() {
                        let ticks = (u64::from(kernel.dwHighDateTime) << 32)
                            | u64::from(kernel.dwLowDateTime);
                        // Ticks are 100 nanoseconds.
                        info.kernel_time = ticks / 10_000;
                    }
                }
            }
            if !p.path.is_empty() {
                let about = self
                    .about
                    .entry(p.path.clone())
                    .or_insert_with(|| about(&p.path));
                info.description = about.description.clone();
                info.company = about.company.clone();
                info.version = about.version.clone();
            }
            if !p.path.is_empty() && p.look {
                let found = self.signatures.look(&p.path);
                info.signed = match &found {
                    Some((Signed::Yes, _)) => "Signed",
                    Some((Signed::No, _)) => "Unsigned",
                    Some((Signed::Bad, _)) => "Bad signature",
                    None => "",
                };
                info.signer = found.map(|f| f.1).unwrap_or_default();
            }
            info.path = p.path;
            result.insert(p.pid, info);
        }
        self.owners = alive;
        self.switches = switches;
        result
    }
}

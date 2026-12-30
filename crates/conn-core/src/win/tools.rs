//! The Processes page's tools: run a program, restart the desktop, find what
//! holds a file, list a process's libraries, save a memory dump and act on a
//! process's windows.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_MORE_DATA, ERROR_SUCCESS, FILETIME, HANDLE, HWND, LPARAM, POINT, WPARAM,
};
use windows::Win32::Security::Cryptography::{CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW};
use windows::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
    WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvSignerFromChain,
    WTHelperProvDataFromStateData, WinVerifyTrust,
};
use windows::Win32::System::Diagnostics::Debug::{
    MiniDumpWithDataSegs, MiniDumpWithFullMemory, MiniDumpWithHandleData, MiniDumpWithThreadInfo,
    MiniDumpWriteDump,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, PROCESSENTRY32W,
    Process32FirstW, Process32NextW, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32, TH32CS_SNAPPROCESS,
    TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::RemoteDesktop::WTSLogoffSession;
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};
use windows::Win32::System::Threading::{
    GetThreadTimes, OpenProcess, OpenThread, PROCESS_DUP_HANDLE, PROCESS_QUERY_INFORMATION,
    PROCESS_VM_READ, THREAD_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GetAncestor, GetCursorPos, GetWindowThreadProcessId, IsWindowVisible,
    PostMessageW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow,
    ShowWindow, WM_CLOSE, WindowFromPoint,
};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, w};

use crate::procs::WindowAction;

/// Split a typed command into the program and what follows it.
pub fn split(line: &str) -> (String, String) {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix('"') {
        let (program, arguments) = rest.split_once('"').unwrap_or((rest, ""));
        return (program.to_owned(), arguments.trim().to_owned());
    }
    // A path may hold spaces, so a known ending marks where it stops.
    let lower = line.to_ascii_lowercase();
    let end = [".exe", ".bat", ".cmd", ".msc", ".lnk"]
        .iter()
        .filter_map(|kind| {
            lower
                .match_indices(kind)
                .map(|(at, _)| at + kind.len())
                .find(|end| lower[*end..].chars().next().is_none_or(|c| c == ' '))
        })
        .min()
        .or_else(|| line.find(' '))
        .unwrap_or(line.len());
    (line[..end].to_owned(), line[end..].trim().to_owned())
}

/// Start a program, a document or a folder, as the Run box would.
pub fn run(line: &str, admin: bool) -> Result<(), String> {
    let (program, arguments) = split(line);
    if program.is_empty() {
        return Err("Type what to run.".to_owned());
    }
    // SAFETY: every string lives for the whole call.
    let result = unsafe {
        ShellExecuteW(
            None,
            if admin { w!("runas") } else { w!("open") },
            &HSTRING::from(program),
            &HSTRING::from(arguments),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err("Windows could not start it.".to_owned())
    }
}

/// End the desktop shell and start it again. Open folder windows close.
pub fn restart_explorer(explorers: &[u32]) -> Result<(), String> {
    for pid in explorers {
        crate::win::engine::end_shell(*pid)?;
    }
    // Windows usually brings the shell back by itself.
    std::thread::sleep(std::time::Duration::from_secs(2));
    // SAFETY: a window lookup with a constant class name.
    let back = unsafe {
        windows::Win32::UI::WindowsAndMessaging::FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())
    }
    .is_ok();
    if back {
        Ok(())
    } else {
        run("explorer.exe", false)
    }
}

/// The programs that hold a file open.
pub fn locks(path: &Path) -> Result<Vec<(u32, String)>, String> {
    let files = if path.is_dir() {
        files_in(path)
    } else if path.is_file() {
        vec![path.to_path_buf()]
    } else {
        return Err("Give the full path of a file or a folder.".to_owned());
    };
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let mut session = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: the key buffer is the documented length.
    let started = unsafe { RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())) };
    if started != ERROR_SUCCESS {
        return Err(format!("Windows refused, code {}.", started.0));
    }
    let names: Vec<HSTRING> = files.iter().map(|f| HSTRING::from(f.as_os_str())).collect();
    let pointers: Vec<PCWSTR> = names.iter().map(|n| PCWSTR(n.as_ptr())).collect();
    let result = (|| {
        // SAFETY: the paths live in `names` for the whole call.
        let added = unsafe { RmRegisterResources(session, Some(&pointers), None, None) };
        if added != ERROR_SUCCESS {
            return Err(format!("Windows refused, code {}.", added.0));
        }
        let mut list = vec![RM_PROCESS_INFO::default(); 64];
        let (mut needed, mut count, mut reasons) = (0, list.len() as u32, 0);
        // SAFETY: the list holds `count` entries.
        let status = unsafe {
            RmGetList(
                session,
                &mut needed,
                &mut count,
                Some(list.as_mut_ptr()),
                &mut reasons,
            )
        };
        if status != ERROR_SUCCESS && status != ERROR_MORE_DATA {
            return Err(format!("Windows refused, code {}.", status.0));
        }
        Ok(list
            .iter()
            .take((count as usize).min(list.len()))
            .map(|p| {
                let length = p.strAppName.iter().position(|c| *c == 0).unwrap_or(0);
                (
                    p.Process.dwProcessId,
                    String::from_utf16_lossy(&p.strAppName[..length]),
                )
            })
            .collect())
    })();
    // SAFETY: the session started above is ended once.
    let _ = unsafe { RmEndSession(session) };
    result
}

/// The most files of a folder that are asked about.
const FILES: usize = 2000;

/// The files under a folder, links not followed.
fn files_in(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(entry.path()),
                Ok(kind) if kind.is_file() => found.push(entry.path()),
                _ => {}
            }
            if found.len() >= FILES {
                return found;
            }
        }
    }
    found
}

/// Start a program as another user. Windows asks for the name and password
/// itself; Conn never sees them.
pub fn run_as_other(line: &str) -> Result<(), String> {
    let (program, arguments) = split(line);
    if program.is_empty() {
        return Err("Type what to run.".to_owned());
    }
    // SAFETY: every string lives for the whole call.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runasuser"),
            &HSTRING::from(program),
            &HSTRING::from(arguments),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err("Windows could not start it as another user.".to_owned())
    }
}

/// A process's threads, those that used the most processor first.
pub fn threads(pid: u32) -> Result<Vec<String>, String> {
    // SAFETY: a snapshot, closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }
        .map_err(|_| "Windows will not list threads.".to_owned())?;
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    // SAFETY: the entry is the size it says.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) }.is_ok();
    while more {
        if entry.th32OwnerProcessID == pid {
            found.push((
                thread_time(entry.th32ThreadID),
                entry.th32ThreadID,
                entry.tpBasePri,
            ));
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snapshot, &mut entry) }.is_ok();
    }
    // SAFETY: opened above, closed once.
    let _ = unsafe { CloseHandle(snapshot) };
    found.sort_by_key(|(time, id, _)| (std::cmp::Reverse(*time), *id));
    Ok(found
        .into_iter()
        .map(|(time, id, priority)| {
            let used = time.map_or_else(
                || "time not shown".to_owned(),
                |t| format!("{:.1} s of processor time", t as f64 / 10_000_000.0),
            );
            format!("Thread {id}, priority {priority}, {used}")
        })
        .collect())
}

/// Processor time a thread has used, in 100 nanosecond steps.
fn thread_time(id: u32) -> Option<u64> {
    // SAFETY: asks only to look; closed below.
    let thread = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, id) }.ok()?;
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: four valid outputs.
    let read = unsafe { GetThreadTimes(thread, created, exited, kernel, user) };
    // SAFETY: opened above, closed once.
    let _ = unsafe { CloseHandle(thread) };
    read.ok()?;
    let ticks = |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Some(ticks(kernel) + ticks(user))
}

/// What Windows' trust check answers for a file's own signature: 0 is trusted.
pub fn trust(path: &Path) -> u32 {
    signer_of(path).0
}

/// Windows' verdict on the signature inside a file, and who it names as the
/// signer. Nothing is fetched from the network.
pub fn signer_of(path: &Path) -> (u32, String) {
    let name = HSTRING::from(path.as_os_str());
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(name.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: the structures are complete and live for both calls.
    unsafe {
        let result = WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast());
        let signer = signer_name(data.hWVTStateData).unwrap_or_default();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast());
        (result as u32, signer)
    }
}

/// The signer's name from the state of a check that is still open.
///
/// # Safety
/// `state` must come from a `WinVerifyTrust` call that has not been closed.
unsafe fn signer_name(state: HANDLE) -> Option<String> {
    // SAFETY: the helpers return pointers into the open state, or null.
    unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return None;
        }
        let certificate = (*(*signer).pasCertChain).pCert;
        if certificate.is_null() {
            return None;
        }
        let mut name = [0u16; 256];
        let length = CertGetNameStringW(
            certificate,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            None,
            Some(&mut name),
        ) as usize;
        // The length counts the closing zero.
        (length > 1).then(|| String::from_utf16_lossy(&name[..length - 1]))
    }
}

/// Whether the signature inside a program file holds. Nothing is fetched from
/// the network, so a withdrawn certificate is not noticed.
pub fn signature(path: &Path) -> String {
    match trust(path) {
        0 => "The signature in this file is valid.".to_owned(),
        // TRUST_E_NOSIGNATURE
        0x800b_0100 => "No signature inside this file. Windows' own files are often signed \
                        in a separate list, which this does not check."
            .to_owned(),
        // TRUST_E_BAD_DIGEST
        0x8009_6010 => "Warning: the file was changed after it was signed.".to_owned(),
        code => format!("The signature is not trusted (code {code:#010x})."),
    }
}

/// The ids of the running programs with this file name.
pub fn named(name: &str) -> Vec<u32> {
    // SAFETY: a snapshot, closed below.
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    // SAFETY: the entry is the size it says.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        let length = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
        if String::from_utf16_lossy(&entry.szExeFile[..length]).eq_ignore_ascii_case(name) {
            found.push(entry.th32ProcessID);
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    // SAFETY: opened above, closed once.
    let _ = unsafe { CloseHandle(snapshot) };
    found
}

/// Sign a user out. Their unsaved work is lost.
pub fn sign_out(session: u32) -> Result<(), String> {
    // SAFETY: the local computer and a session number.
    unsafe { WTSLogoffSession(None, session, false) }.map_err(|e| {
        format!("Windows would not sign that user out. It needs administrator rights ({e}).")
    })
}

/// Wait for the left button to be let go, then give the process whose window
/// is under the pointer, unless that is Conn's own. A button that was only
/// clicked is given 3 seconds to move the pointer.
pub fn dragged_to() -> Option<u32> {
    // The top bit says the button is down now.
    // SAFETY: a key number.
    let down = || unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } < 0;
    let began = Instant::now();
    while down() && began.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(30));
    }
    if began.elapsed() < Duration::from_millis(400) {
        std::thread::sleep(Duration::from_secs(3));
    }
    under_pointer().filter(|&pid| pid != std::process::id())
}

/// The process whose window is under the pointer.
pub fn under_pointer() -> Option<u32> {
    let mut at = POINT::default();
    // SAFETY: a valid output.
    unsafe { GetCursorPos(&mut at) }.ok()?;
    // SAFETY: any point is allowed; no window there gives null.
    let window = unsafe { WindowFromPoint(at) };
    if window.is_invalid() {
        return None;
    }
    // The window the user means, not a control inside it.
    // SAFETY: the window was just found.
    let top = unsafe { GetAncestor(window, GA_ROOT) };
    let mut pid = 0;
    // SAFETY: a closed window only gives 0.
    unsafe { GetWindowThreadProcessId(top, Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

/// Open Windows' just-in-time debugger on a process, where one is set up.
pub fn debug(pid: u32) -> Result<(), String> {
    let system = std::env::var_os("SystemRoot").ok_or("Windows' folder is unknown.")?;
    let tool = PathBuf::from(system).join(r"System32\vsjitdebugger.exe");
    if !tool.is_file() {
        return Err("No debugger is installed. Visual Studio brings one.".to_owned());
    }
    std::process::Command::new(tool)
        .args(["-p", &pid.to_string()])
        .spawn()
        .map(drop)
        .map_err(|e| e.to_string())
}

/// The libraries a process has loaded.
pub fn modules(pid: u32) -> Result<Vec<String>, String> {
    // SAFETY: a snapshot, closed below.
    let snapshot =
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid) }
            .map_err(|_| "Windows will not list this program's libraries.".to_owned())?;
    let mut entry = MODULEENTRY32W {
        dwSize: size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    // SAFETY: the entry is the size it says.
    let mut more = unsafe { Module32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        let length = entry
            .szExePath
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(entry.szExePath.len());
        found.push(String::from_utf16_lossy(&entry.szExePath[..length]));
        // SAFETY: as above.
        more = unsafe { Module32NextW(snapshot, &mut entry) }.is_ok();
    }
    // SAFETY: opened above, closed once.
    let _ = unsafe { CloseHandle(snapshot) };
    found.sort_by_key(|p| p.to_lowercase());
    Ok(found)
}

/// Save a process's memory to a file in `folder`. It holds whatever the program
/// held, passwords included.
pub fn dump(pid: u32, name: &str, folder: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let safe: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = folder.join(format!("{safe}-{pid}-{time}.dmp"));
    // SAFETY: the rights a dump needs.
    let process = unsafe {
        OpenProcess(
            PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_DUP_HANDLE,
            false,
            pid,
        )
    }
    .map_err(|e| e.message())?;
    // SAFETY: the handle was just opened and is owned here.
    let process = unsafe { OwnedHandle::from_raw_handle(process.0) };
    let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    let kind = MiniDumpWithFullMemory
        | MiniDumpWithHandleData
        | MiniDumpWithThreadInfo
        | MiniDumpWithDataSegs;
    // SAFETY: both handles are open for the whole call.
    let written = unsafe {
        MiniDumpWriteDump(
            HANDLE(process.as_raw_handle()),
            pid,
            HANDLE(file.as_raw_handle()),
            kind,
            None,
            None,
            None,
        )
    };
    match written {
        Ok(()) => Ok(path),
        Err(e) => {
            drop(file);
            let _ = std::fs::remove_file(&path);
            Err(e.message())
        }
    }
}

struct Search {
    pid: u32,
    found: Vec<HWND>,
}

fn windows_of(pid: u32) -> Vec<HWND> {
    unsafe extern "system" fn found(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: the pointer is the `Search` passed below, alive for the call.
        unsafe {
            let search = &mut *(search.0 as *mut Search);
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            if pid == search.pid && IsWindowVisible(window).as_bool() {
                search.found.push(window);
            }
        }
        true.into()
    }
    let mut search = Search {
        pid,
        found: Vec::new(),
    };
    // SAFETY: the callback only runs during this call.
    let _ = unsafe { EnumWindows(Some(found), LPARAM((&raw mut search) as isize)) };
    search.found
}

pub fn window_action(pid: u32, action: WindowAction) -> Result<(), String> {
    let windows = windows_of(pid);
    if windows.is_empty() {
        return Err("That program has no window.".to_owned());
    }
    for window in windows {
        // SAFETY: a window that closed meanwhile only fails.
        unsafe {
            match action {
                WindowAction::Front => {
                    let _ = ShowWindow(window, SW_RESTORE);
                    let _ = SetForegroundWindow(window);
                }
                WindowAction::Restore => {
                    let _ = ShowWindow(window, SW_RESTORE);
                }
                WindowAction::Minimize => {
                    let _ = ShowWindow(window, SW_MINIMIZE);
                }
                WindowAction::Maximize => {
                    let _ = ShowWindow(window, SW_MAXIMIZE);
                }
                // Asks the program to close, so it can offer to save.
                WindowAction::Close => {
                    PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0))
                        .map_err(|e| e.message())?;
                }
            }
        }
    }
    Ok(())
}

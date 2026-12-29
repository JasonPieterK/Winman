//! The Processes page's tools: run a program, restart the desktop, find what
//! holds a file, list a process's libraries, save a memory dump and act on a
//! process's windows.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_MORE_DATA, ERROR_SUCCESS, HANDLE, HWND, LPARAM, WPARAM,
};
use windows::Win32::System::Diagnostics::Debug::{
    MiniDumpWithDataSegs, MiniDumpWithFullMemory, MiniDumpWithHandleData, MiniDumpWithThreadInfo,
    MiniDumpWriteDump,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE,
    TH32CS_SNAPMODULE32,
};
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_DUP_HANDLE, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SW_MAXIMIZE, SW_MINIMIZE,
    SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindow, WM_CLOSE,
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
    if !path.is_file() {
        return Err("Give the full path of a file. Folders cannot be checked.".to_owned());
    }
    let mut session = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: the key buffer is the documented length.
    let started = unsafe { RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())) };
    if started != ERROR_SUCCESS {
        return Err(format!("Windows refused, code {}.", started.0));
    }
    let name = HSTRING::from(path.as_os_str());
    let result = (|| {
        // SAFETY: one path that lives for the call.
        let added =
            unsafe { RmRegisterResources(session, Some(&[PCWSTR(name.as_ptr())]), None, None) };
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

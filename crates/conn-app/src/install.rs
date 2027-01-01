//! Putting Conn into Program Files for all users, taking it off again, and
//! starting it at sign in. All of it needs administrator rights, which Conn's
//! window has. The sign in task runs with those rights and without a prompt, so
//! it may only run a file that a program without them cannot replace.

use std::os::windows::process::CommandExt as _;
use std::path::{Component, Path, PathBuf};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, IPersistFile,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_ProgramFiles,
    FOLDERID_ProgramFilesX86, FOLDERID_Programs, FOLDERID_PublicDesktop, FOLDERID_System,
    IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, w};

pub const EXTRAS: [&str; 7] = [
    "IntelMSR.bin",
    "AMDFamily17.bin",
    "LpcIO.bin",
    "IntelMCHBAR.bin",
    "SmbusI801.bin",
    "SmbusPIIX4.bin",
    "PawnIO-modules-COPYING.txt",
];
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Conn";

/// A folder as Windows knows it. Environment variables could be made up.
fn known(id: &GUID) -> Result<PathBuf, String> {
    // SAFETY: a known folder's id; the text returned is freed once.
    unsafe {
        let text = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(|e| e.message())?;
        let path = text.to_string().map_err(|e| e.to_string());
        CoTaskMemFree(Some(text.0.cast_const().cast()));
        path.map(PathBuf::from)
    }
}

/// Whether `path` is inside `root`, by whole names, not by letters.
fn under(path: &Path, root: &Path) -> bool {
    let lower = |c: Component| c.as_os_str().to_string_lossy().to_lowercase();
    if path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    let mut names = path.components().map(lower);
    root.components()
        .map(lower)
        .all(|r| names.next() == Some(r))
        && names.next().is_some()
}

/// Only an administrator can replace a file in Program Files.
fn protected(exe: &Path) -> bool {
    [FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86]
        .iter()
        .any(|id| known(id).is_ok_and(|root| under(exe, &root)))
}

pub(crate) fn folder() -> Result<PathBuf, String> {
    Ok(known(&FOLDERID_ProgramFiles)?.join("Conn"))
}

fn shortcut() -> Result<PathBuf, String> {
    Ok(known(&FOLDERID_CommonPrograms)?.join("Conn.lnk"))
}

/// The installed program, if there is one.
pub fn installed() -> Option<PathBuf> {
    let exe = folder().ok()?.join("conn.exe");
    exe.exists().then_some(exe)
}

/// Whether setup put Conn here, and not only Conn's background service.
pub fn registered() -> bool {
    has_value(HKEY_LOCAL_MACHINE, UNINSTALL, w!("DisplayName"))
}

fn set_text(key: HKEY, name: &str, value: &str) -> Result<(), String> {
    let bytes: Vec<u8> = value
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    // SAFETY: the key is open for writing and the bytes are a wide string.
    let status = unsafe { RegSetValueExW(key, &HSTRING::from(name), None, REG_SZ, Some(&bytes)) };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Windows refused, code {}.", status.0))
    }
}

fn create(root: HKEY, path: &str) -> Result<HKEY, String> {
    let mut key = HKEY::default();
    // SAFETY: the path is a valid wide string and `key` a valid output.
    let status = unsafe {
        RegCreateKeyExW(
            root,
            &HSTRING::from(path),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(key)
    } else {
        Err(format!("Windows refused, code {}.", status.0))
    }
}

fn close(key: HKEY) {
    // SAFETY: the key was opened by us and is closed once.
    let _ = unsafe { RegCloseKey(key) };
}

const TASK: &str = "Conn";
const NO_WINDOW: u32 = 0x0800_0000;

fn system(program: &str) -> Result<PathBuf, String> {
    Ok(known(&FOLDERID_System)?.join(program))
}

fn quietly(program: &str, args: &[&str]) -> Result<bool, String> {
    std::process::Command::new(system(program)?)
        .args(args)
        // A module in the user's own folders must not run with these rights.
        .env("PSModulePath", system(r"WindowsPowerShell\v1.0\Modules")?)
        .creation_flags(NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .map_err(|e| e.to_string())
}

fn has_task() -> bool {
    quietly("schtasks.exe", &["/Query", "/TN", TASK]).unwrap_or(false)
}

fn has_value(root: HKEY, path: &str, name: PCWSTR) -> bool {
    let mut key = HKEY::default();
    // SAFETY: a valid path and output.
    let status =
        unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_QUERY_VALUE, &mut key) };
    if status != ERROR_SUCCESS {
        return false;
    }
    // SAFETY: only asks whether the value is there.
    let found = unsafe { RegQueryValueExW(key, name, None, None, None, None) };
    close(key);
    found == ERROR_SUCCESS
}

/// The value older versions wrote. Such a start asks for rights.
fn has_run_value() -> bool {
    has_value(HKEY_CURRENT_USER, RUN, w!("Conn"))
}

fn delete_run_value() -> Result<(), String> {
    let key = create(HKEY_CURRENT_USER, RUN)?;
    // SAFETY: the key is open for writing.
    let _ = unsafe { RegDeleteValueW(key, w!("Conn")) };
    close(key);
    Ok(())
}

pub fn starts_at_sign_in() -> bool {
    has_task()
}

/// The copy that would start at sign in.
fn sign_in_exe() -> Result<PathBuf, String> {
    installed()
        .map_or_else(std::env::current_exe, Ok)
        .map_err(|e| e.to_string())
}

pub fn can_start_at_sign_in() -> bool {
    sign_in_exe().is_ok_and(|exe| protected(&exe))
}

/// The PowerShell that makes the task. The defaults would not start it on
/// battery, and would end it after three days.
fn register(exe: &str) -> String {
    let exe = exe.replace('\'', "''");
    format!(
        "$ErrorActionPreference='Stop';\
         $me=[Security.Principal.WindowsIdentity]::GetCurrent().Name;\
         Register-ScheduledTask -Force -TaskName '{TASK}' \
         -Action (New-ScheduledTaskAction -Execute '{exe}' -Argument '--tray') \
         -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $me) \
         -Principal (New-ScheduledTaskPrincipal -UserId $me -LogonType Interactive -RunLevel Highest) \
         -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries \
         -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0 -Priority 5)"
    )
}

/// Start with Windows, with administrator rights and no prompt. Turning it on
/// needs those rights; turning it off asks for them if they are not held.
pub fn set_start_at_sign_in(on: bool) -> Result<(), String> {
    if on {
        let exe = sign_in_exe()?;
        if !protected(&exe) {
            return Err(
                "Install Conn first. Only a copy in Program Files can start with Windows."
                    .to_owned(),
            );
        }
        let script = register(&exe.display().to_string());
        let args = ["-NoProfile", "-NonInteractive", "-Command", &script];
        if !quietly(r"WindowsPowerShell\v1.0\powershell.exe", &args)? {
            return Err("Windows would not make the task.".to_owned());
        }
    } else if has_task() {
        let delete = ["/Delete", "/TN", TASK, "/F"];
        if !quietly("schtasks.exe", &delete)? {
            crate::sys::run_as_admin(&system("schtasks.exe")?, &delete.join(" "));
        }
    }
    delete_run_value()
}

/// Move an older sign in entry to the task. Where that cannot be done, starting
/// with Windows is off.
pub fn move_sign_in_to_task() {
    if has_run_value() && set_start_at_sign_in(true).is_err() {
        let _ = delete_run_value();
    }
}

fn link(target: &Path, at: &Path) -> windows::core::Result<()> {
    // SAFETY: COM is started on this thread; a second call only says so. Every
    // string lives for the call it is passed to.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(target.as_os_str()))?;
        shell.SetDescription(w!("Conn"))?;
        shell
            .cast::<IPersistFile>()?
            .Save(&HSTRING::from(at.as_os_str()), true)
    }
}

/// Copy this program into Program Files, with a Start menu entry and a line in
/// Windows' list of installed apps, and take away an older copy for one user.
pub fn install() -> Result<(), String> {
    let folder = folder()?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let exe = folder.join("conn.exe");
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    if own != exe {
        std::fs::copy(&own, &exe).map_err(|e| e.to_string())?;
    }
    // The sensor modules and their licence travel with the program.
    if let Some(beside) = own.parent() {
        for name in EXTRAS {
            if beside != folder && beside.join(name).exists() {
                std::fs::copy(beside.join(name), folder.join(name)).map_err(|e| e.to_string())?;
            }
        }
    }
    link(&exe, &shortcut()?).map_err(|e| e.message())?;
    let key = create(HKEY_LOCAL_MACHINE, UNINSTALL)?;
    let shown = exe.display().to_string();
    let result = [
        ("DisplayName", "Conn".to_owned()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").to_owned()),
        ("Publisher", "Conn".to_owned()),
        ("DisplayIcon", shown.clone()),
        ("InstallLocation", folder.display().to_string()),
        ("UninstallString", format!("\"{shown}\" --uninstall")),
    ]
    .iter()
    .try_for_each(|(name, value)| set_text(key, name, value));
    for name in ["NoModify", "NoRepair"] {
        // SAFETY: the key is open and the value is four bytes.
        unsafe {
            let _ = RegSetValueExW(
                key,
                &HSTRING::from(name),
                None,
                REG_DWORD,
                Some(&1u32.to_le_bytes()),
            );
        }
    }
    close(key);
    remove_old();
    result
}

/// The install of older versions, for one user only. Saved values stay.
fn remove_old() {
    let Ok(local) = known(&FOLDERID_LocalAppData) else {
        return;
    };
    let folder = local.join(r"Programs\Conn");
    // A link could point anywhere, and these rights reach everywhere.
    let real = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_symlink());
    if folder.parent().is_some_and(real) && real(&folder) {
        for name in ["conn.exe", "conn.old", "uninstall.exe", "LICENSE"]
            .iter()
            .chain(&EXTRAS)
        {
            let _ = std::fs::remove_file(folder.join(name));
        }
        let _ = std::fs::remove_dir(&folder);
    }
    for id in [FOLDERID_Programs, FOLDERID_Desktop] {
        if let Ok(at) = known(&id) {
            let _ = std::fs::remove_file(at.join("Conn.lnk"));
        }
    }
    // SAFETY: a key of our own with no subkeys.
    let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL)) };
}

/// Remove the entries, then leave Windows' own command line to delete the
/// program, since a running program cannot delete itself.
pub fn uninstall(with_data: bool) -> Result<(), String> {
    set_start_at_sign_in(false)?;
    // Neither may go on pointing at a program that is about to be deleted.
    crate::taskmgr::restore()?;
    if conn_core::win::helper::state().is_some() {
        conn_core::win::helper::remove(false)?;
    }
    let _ = std::fs::remove_file(shortcut()?);
    let _ = std::fs::remove_file(known(&FOLDERID_PublicDesktop)?.join("Conn.lnk"));
    // SAFETY: a key of our own with no subkeys.
    let _ = unsafe { RegDeleteKeyW(HKEY_LOCAL_MACHINE, &HSTRING::from(UNINSTALL)) };
    if with_data {
        let data = known(&FOLDERID_LocalAppData)?.join("Conn");
        if data.is_dir() {
            std::fs::remove_dir_all(data).map_err(|e| e.to_string())?;
        }
    }
    // Not a copy of Conn in the temporary folder: it could be swapped there.
    let folder = folder()?;
    let files: String = ["conn.exe", "conn.old", "uninstall.exe", "LICENSE"]
        .iter()
        .chain(&EXTRAS)
        .map(|name| format!(" \"{}\"", folder.join(name).display()))
        .collect();
    // What an update left behind.
    let _ = std::fs::remove_dir_all(folder.join("update"));
    let system32 = system("")?;
    std::process::Command::new(system("cmd.exe")?)
        .raw_arg(format!(
            "/d /c \"\"{}\" -n 4 127.0.0.1 >nul & del /q{files} & rmdir \"{}\"\"",
            system("PING.EXE")?.display(),
            folder.display()
        ))
        .current_dir(system32)
        .creation_flags(NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_folder_names_count_as_protected() {
        let root = Path::new(r"C:\Program Files");
        assert!(under(Path::new(r"C:\Program Files\Conn\conn.exe"), root));
        assert!(under(Path::new(r"c:\PROGRAM FILES\Conn\conn.exe"), root));
        for bad in [
            r"C:\Program Files Evil\conn.exe",
            r"C:\Program Files",
            r"C:\Program Files\..\Users\x\conn.exe",
            r"C:\Users\x\Program Files\conn.exe",
            r"D:\Program Files\conn.exe",
            r"\\host\Program Files\conn.exe",
        ] {
            assert!(!under(Path::new(bad), root), "{bad}");
        }
    }

    // It writes to Program Files, so it runs only as administrator on a PC
    // without Conn.
    #[test]
    fn installs_and_starts_at_sign_in() {
        if !conn_power::process::is_elevated() || installed().is_some() {
            return;
        }
        install().unwrap();
        let exe = installed().unwrap();
        assert!(registered() && shortcut().unwrap().exists());
        set_start_at_sign_in(true).unwrap();
        assert!(starts_at_sign_in());
        set_start_at_sign_in(false).unwrap();
        assert!(!starts_at_sign_in());
        std::fs::remove_file(exe).unwrap();
        std::fs::remove_file(shortcut().unwrap()).unwrap();
        // SAFETY: the key this test just made.
        let _ = unsafe { RegDeleteKeyW(HKEY_LOCAL_MACHINE, &HSTRING::from(UNINSTALL)) };
    }
}

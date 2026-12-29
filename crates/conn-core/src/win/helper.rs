//! Conn's background service: it lets a Conn that is not run as administrator
//! still see each program's network use and each drive's health.
//!
//! It only reads. It answers one account, over a local pipe, and only a program
//! whose file is exactly its own. It takes no commands that change anything.

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{BufRead, BufReader, Write};
use std::mem::ManuallyDrop;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicPtr, Ordering};

use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Services::{
    ChangeServiceConfigW, CloseServiceHandle, ControlService, CreateServiceW, DeleteService,
    OpenSCManagerW, OpenServiceW, QueryServiceStatus, RegisterServiceCtrlHandlerExW, SC_HANDLE,
    SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE, SERVICE_ACCEPT_STOP, SERVICE_ALL_ACCESS,
    SERVICE_AUTO_START, SERVICE_CONTROL_STOP, SERVICE_ERROR_NORMAL, SERVICE_NO_CHANGE,
    SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED,
    SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, SetServiceStatus, StartServiceCtrlDispatcherW,
    StartServiceW,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::health::{self, Health};
use crate::netuse::{self, Traffic};
use crate::win::nettrace::{self, NetTrace};

const NAME: PCWSTR = w!("ConnService");
const PIPE: &str = r"\\.\pipe\ConnService";
const TRACE: &str = "ConnNetworkService";
/// The client may learn who is calling, never act as them.
const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;

/// Where the service and the Task Manager replacement keep their copy of Conn:
/// only an administrator can change files there.
pub fn copy_path() -> Option<PathBuf> {
    let folder = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles"))?;
    Some(PathBuf::from(folder).join(r"Conn\conn.exe"))
}

/// The signed-in account's security id, such as `S-1-5-21-…`.
pub fn my_sid() -> Option<String> {
    let mut token = HANDLE::default();
    // SAFETY: opens this process's own token.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.ok()?;
    let mut buffer = [0u64; 32];
    let mut size = 0;
    // SAFETY: the buffer is as long as the size given.
    let read = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut size,
        )
    };
    // SAFETY: opened above, closed once.
    let _ = unsafe { CloseHandle(token) };
    read.ok()?;
    // SAFETY: the buffer now starts with a `TOKEN_USER` pointing inside it.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut text = PWSTR::null();
    // SAFETY: the id is valid; Windows allocates the text.
    unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) }.ok()?;
    // SAFETY: a terminated wide string that is freed once, after reading.
    unsafe {
        let found = text.to_string().ok();
        LocalFree(Some(HLOCAL(text.0.cast())));
        found
    }
}

fn hash(path: &Path) -> Option<[u8; 32]> {
    let bytes = std::fs::read(path).ok()?;
    Some(Sha256::digest(&bytes).into())
}

fn image_of(pid: u32) -> Option<PathBuf> {
    let mut buffer = [0u16; 2048];
    let mut length = buffer.len() as u32;
    // SAFETY: asks only to look; the buffer is `length` long; the handle is
    // closed once.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
    }
    Some(PathBuf::from(String::from_utf16_lossy(
        &buffer[..length as usize],
    )))
}

/// Whether the program at the other end is this very build of Conn.
fn is_conn(pipe: HANDLE, own: &[u8; 32]) -> bool {
    let mut pid = 0;
    // SAFETY: the pipe is connected and `pid` is a valid output.
    unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) }.is_ok()
        && image_of(pid).and_then(|p| hash(&p)).as_ref() == Some(own)
}

/// Answer one program until it hangs up.
fn serve(pipe: std::fs::File) {
    let pipe = ManuallyDrop::new(pipe);
    let mut reader = BufReader::new(&*pipe);
    let mut writer = &*pipe;
    let mut trace = None;
    let mut line = String::new();
    loop {
        line.clear();
        // A short line is all a request ever is.
        if std::io::Read::take(&mut reader, 64)
            .read_line(&mut line)
            .unwrap_or(0)
            == 0
        {
            return;
        }
        let ask = line.trim();
        let mut answer = if ask == "net" {
            if trace.is_none() {
                trace = NetTrace::start(TRACE).ok();
            }
            trace
                .as_ref()
                .map_or_else(String::new, |t| netuse::to_lines(&t.totals()))
        } else if let Some(mount) = ask.strip_prefix("health ") {
            crate::win::machine::drive_health(mount)
                .map_or_else(String::new, |h| format!("{}\n", health::to_line(&h)))
        } else {
            return;
        };
        answer.push_str("end\n");
        if writer.write_all(answer.as_bytes()).is_err() {
            return;
        }
    }
}

fn listen(sid: &str) -> Option<()> {
    let own = hash(&std::env::current_exe().ok()?)?;
    let rules = HSTRING::from(format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{sid})"));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the text is valid; Windows allocates the descriptor, which lives
    // as long as the service.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &rules,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
    }
    .ok()?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: the name and attributes are valid for the call.
    let pipe = unsafe {
        CreateNamedPipeW(
            &HSTRING::from(PIPE),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            4096,
            0,
            Some(&attributes),
        )
    };
    if pipe.is_invalid() {
        return None;
    }
    loop {
        // SAFETY: the pipe is open. An error here means a client already came.
        let _ = unsafe { ConnectNamedPipe(pipe, None) };
        if is_conn(pipe, &own) {
            // SAFETY: the file borrows the handle; `serve` never closes it.
            serve(unsafe { std::fs::File::from_raw_handle(pipe.0) });
        }
        // SAFETY: the pipe is open.
        let _ = unsafe { DisconnectNamedPipe(pipe) };
    }
}

static SID: OnceLock<String> = OnceLock::new();
static STATUS: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

fn report(state: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE) {
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP
        } else {
            0
        },
        ..SERVICE_STATUS::default()
    };
    let handle = SERVICE_STATUS_HANDLE(STATUS.load(Ordering::Acquire));
    // SAFETY: the handle came from registering this service.
    let _ = unsafe { SetServiceStatus(handle, &status) };
}

unsafe extern "system" fn control(code: u32, _: u32, _: *mut c_void, _: *mut c_void) -> u32 {
    if code == SERVICE_CONTROL_STOP {
        nettrace::end(TRACE);
        report(SERVICE_STOPPED);
        // The pipe thread is blocked waiting; ending the program frees it.
        std::process::exit(0);
    }
    0
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    // SAFETY: registers this program's own control function.
    let Ok(handle) = (unsafe { RegisterServiceCtrlHandlerExW(NAME, Some(control), None) }) else {
        return;
    };
    STATUS.store(handle.0, Ordering::Release);
    report(SERVICE_RUNNING);
    if let Some(sid) = SID.get() {
        let _ = listen(sid);
    }
    report(SERVICE_STOPPED);
}

/// Run as the service. Only Windows' service manager starts it this way.
pub fn run(sid: &str) {
    let valid = sid.starts_with("S-1-") && sid[2..].chars().all(|c| c.is_ascii_digit() || c == '-');
    if !valid {
        return;
    }
    let _ = SID.set(sid.to_owned());
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(NAME.0.cast_mut()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table ends with an empty entry and outlives the call.
    let _ = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
}

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: opened by us, closed once.
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

fn manager(access: u32) -> Result<Handle, String> {
    // SAFETY: the local machine and the default database.
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access) }
        .map(Handle)
        .map_err(|_| "Run Conn as administrator to change this.".to_owned())
}

fn open(manager: &Handle, access: u32) -> Option<Handle> {
    // SAFETY: the manager is open and the name is constant.
    unsafe { OpenServiceW(manager.0, NAME, access) }
        .ok()
        .map(Handle)
}

/// `None` when not installed, otherwise whether it is running.
pub fn state() -> Option<bool> {
    let manager = manager(SC_MANAGER_CONNECT).ok()?;
    let service = open(&manager, SERVICE_QUERY_STATUS)?;
    let mut status = SERVICE_STATUS::default();
    // SAFETY: the handle may query and `status` is a valid output.
    unsafe { QueryServiceStatus(service.0, &mut status) }.ok()?;
    Some(status.dwCurrentState == SERVICE_RUNNING)
}

/// Stop it and wait until it has.
fn stop(service: &Handle) {
    let mut status = SERVICE_STATUS::default();
    // SAFETY: the handle has full access.
    let _ = unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) };
    for _ in 0..50 {
        // SAFETY: as above.
        if unsafe { QueryServiceStatus(service.0, &mut status) }.is_err()
            || status.dwCurrentState == SERVICE_STOPPED
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // The program needs a moment to let go of its file.
    std::thread::sleep(std::time::Duration::from_millis(500));
}

/// Install, repair or update: the copy in Program Files is replaced by this
/// program and the service is started. `sid` is the account it answers.
pub fn install(sid: &str) -> Result<(), String> {
    let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
    let existing = open(&manager, SERVICE_ALL_ACCESS);
    if let Some(service) = &existing {
        stop(service);
    }
    let copy = copy_path().ok_or("Windows does not say where Program Files is.")?;
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    if own != copy {
        copy.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::copy(&own, &copy).map(drop))
            .map_err(|e| format!("Conn could not be copied to Program Files: {e}"))?;
    }
    let command = HSTRING::from(format!("\"{}\" --service {sid}", copy.display()));
    let service = match existing {
        Some(service) => {
            // SAFETY: the handle has full access; the other fields stay.
            unsafe {
                ChangeServiceConfigW(
                    service.0,
                    windows::Win32::System::Services::ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                    SERVICE_AUTO_START,
                    windows::Win32::System::Services::SERVICE_ERROR(SERVICE_NO_CHANGE),
                    &command,
                    PCWSTR::null(),
                    None,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    w!("Conn background readings"),
                )
            }
            .map_err(|e| e.message())?;
            service
        }
        None => {
            // SAFETY: every string is valid; a null account means the system.
            unsafe {
                CreateServiceW(
                    manager.0,
                    NAME,
                    w!("Conn background readings"),
                    SERVICE_ALL_ACCESS,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_AUTO_START,
                    SERVICE_ERROR_NORMAL,
                    &command,
                    PCWSTR::null(),
                    None,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                )
            }
            .map(Handle)
            .map_err(|e| e.message())?
        }
    };
    // SAFETY: the handle may start the service.
    unsafe { StartServiceW(service.0, None) }.map_err(|e| e.message())
}

/// Take the service away. `keep_copy` leaves the program file for the Task
/// Manager replacement, which uses the same one.
pub fn remove(keep_copy: bool) -> Result<(), String> {
    let manager = manager(SC_MANAGER_CONNECT)?;
    if let Some(service) = open(&manager, SERVICE_ALL_ACCESS) {
        stop(&service);
        // SAFETY: the handle has full access.
        unsafe { DeleteService(service.0) }.map_err(|e| e.message())?;
    } else if state().is_some() {
        return Err("Run Conn as administrator to change this.".to_owned());
    }
    if !keep_copy && let Some(copy) = copy_path() {
        let _ = std::fs::remove_file(&copy);
        if let Some(folder) = copy.parent() {
            let _ = std::fs::remove_dir(folder);
        }
    }
    Ok(())
}

/// The window's end of the pipe.
pub struct Client {
    pipe: BufReader<std::fs::File>,
}

impl Client {
    pub fn connect() -> Option<Self> {
        let pipe = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(PIPE)
            .ok()?;
        Some(Self {
            pipe: BufReader::new(pipe),
        })
    }

    fn ask(&mut self, question: &str) -> Option<Vec<String>> {
        writeln!(self.pipe.get_mut(), "{question}").ok()?;
        let mut answer = Vec::new();
        loop {
            let mut line = String::new();
            if self.pipe.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let line = line.trim_end();
            if line == "end" {
                return Some(answer);
            }
            answer.push(line.to_owned());
        }
    }

    pub fn network(&mut self) -> Option<HashMap<u32, Traffic>> {
        Some(
            self.ask("net")?
                .iter()
                .filter_map(|l| netuse::line(l))
                .collect(),
        )
    }

    pub fn health(&mut self, mount: &str) -> Option<Option<Health>> {
        let answer = self.ask(&format!("health {mount}"))?;
        Some(answer.first().and_then(|l| health::from_line(l)))
    }
}

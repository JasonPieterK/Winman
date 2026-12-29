//! Start a program as SYSTEM or as TrustedInstaller.
//!
//! Only an administrator can do this. Conn makes a service that lives for a
//! few seconds: Windows starts it as SYSTEM, it starts the program on the
//! user's desktop, stops, and is deleted. Nothing stays installed and nothing
//! listens for further requests.

use std::ffi::c_void;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, DuplicateTokenEx, GetTokenInformation, LUID_AND_ATTRIBUTES,
    LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SecurityImpersonation, SetTokenInformation,
    TOKEN_ALL_ACCESS, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_PRIVILEGES, TOKEN_QUERY,
    TokenPrimary, TokenPrivileges, TokenSessionId,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Services::{
    CloseServiceHandle, CreateServiceW, DeleteService, OpenSCManagerW, OpenServiceW,
    QueryServiceStatus, QueryServiceStatusEx, RegisterServiceCtrlHandlerExW, SC_HANDLE,
    SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE, SC_STATUS_PROCESS_INFO, SERVICE_ALL_ACCESS,
    SERVICE_DEMAND_START, SERVICE_ERROR_IGNORE, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
    SERVICE_START, SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STATUS_PROCESS, SERVICE_STOPPED,
    SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, SetServiceStatus, StartServiceCtrlDispatcherW,
    StartServiceW,
};
use windows::Win32::System::Threading::{
    CREATE_NEW_CONSOLE, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, GetCurrentProcess,
    GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

/// Who the program runs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    System,
    TrustedInstaller,
}

impl Level {
    pub fn word(self) -> &'static str {
        match self {
            Level::System => "system",
            Level::TrustedInstaller => "trusted",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "system" => Some(Level::System),
            "trusted" => Some(Level::TrustedInstaller),
            _ => None,
        }
    }
}

struct Service(SC_HANDLE);

impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: opened by us, closed once.
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: opened by us, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<String> {
    let bytes = text
        .as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    String::from_utf8(bytes).ok()
}

/// Start `line` at this level. `conn` is Conn's own program file, which the
/// short-lived service runs. With `all`, every privilege the account holds is
/// switched on for the new program.
pub fn run(conn: &Path, line: &str, level: Level, all: bool) -> Result<(), String> {
    if line.trim().is_empty() {
        return Err("Type what to run.".to_owned());
    }
    if line.len() > 8000 {
        return Err("That command is too long.".to_owned());
    }
    let mut session = 0;
    // SAFETY: a valid output.
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }
        .map_err(|e| e.message())?;
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let name = format!("ConnRunOnce{}x{}", std::process::id(), time % 1_000_000_000);
    let command = format!(
        "\"{}\" --run-once {name} {} {} {session} {}",
        conn.display(),
        level.word(),
        u8::from(all),
        hex(line)
    );
    // SAFETY: the local service manager.
    let manager = Service(
        unsafe {
            OpenSCManagerW(
                PCWSTR::null(),
                PCWSTR::null(),
                SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE,
            )
        }
        .map_err(|_| "This needs Conn run as administrator.".to_owned())?,
    );
    let wide = HSTRING::from(name.as_str());
    // SAFETY: every string lives for the call.
    let service = Service(
        unsafe {
            CreateServiceW(
                manager.0,
                &wide,
                &wide,
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_DEMAND_START,
                SERVICE_ERROR_IGNORE,
                &HSTRING::from(command),
                None,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|e| format!("Windows would not make the helper: {}", e.message()))?,
    );
    let outcome = (|| {
        // SAFETY: the service is open.
        unsafe { StartServiceW(service.0, None) }
            .map_err(|e| format!("Windows would not start the helper: {}", e.message()))?;
        let started = Instant::now();
        loop {
            let mut status = SERVICE_STATUS::default();
            // SAFETY: a valid output.
            unsafe { QueryServiceStatus(service.0, &mut status) }.map_err(|e| e.message())?;
            if status.dwCurrentState == SERVICE_STOPPED {
                return match status.dwWin32ExitCode {
                    0 => Ok(()),
                    code => Err(format!(
                        "Windows would not start it: {}",
                        windows::core::Error::from_hresult(
                            windows::Win32::Foundation::WIN32_ERROR(code).to_hresult()
                        )
                        .message()
                    )),
                };
            }
            if started.elapsed() > Duration::from_secs(60) {
                return Err("The helper did not finish.".to_owned());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    })();
    // SAFETY: deleted once; Windows removes it when the last handle closes.
    let _ = unsafe { DeleteService(service.0) };
    outcome
}

struct Job {
    level: Level,
    all: bool,
    session: u32,
    line: String,
}

static JOB: OnceLock<(Job, HSTRING)> = OnceLock::new();
static STATUS: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

fn report(state: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE, exit: u32) {
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwWin32ExitCode: exit,
        ..Default::default()
    };
    let handle = SERVICE_STATUS_HANDLE(STATUS.load(Ordering::SeqCst));
    // SAFETY: the handle came from the registration below.
    let _ = unsafe { SetServiceStatus(handle, &status) };
}

unsafe extern "system" fn control(_: u32, _: u32, _: *mut c_void, _: *mut c_void) -> u32 {
    0
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    let Some((job, name)) = JOB.get() else {
        return;
    };
    // SAFETY: the name lives as long as the program.
    let Ok(handle) = (unsafe { RegisterServiceCtrlHandlerExW(name, Some(control), None) }) else {
        return;
    };
    STATUS.store(handle.0, Ordering::SeqCst);
    report(SERVICE_RUNNING, 0);
    let exit = match launch(job) {
        Ok(()) => 0,
        Err(e) => windows::Win32::Foundation::WIN32_ERROR::from_error(&e).map_or(1, |code| code.0),
    };
    report(SERVICE_STOPPED, exit);
}

/// The service's side: `name level all session line`, as `run` wrote them.
/// Does nothing unless Windows started it as a service.
pub fn service(args: &[String]) {
    let [name, level, all, session, line] = args else {
        return;
    };
    let (Some(level), Ok(session), Some(line)) =
        (Level::from_word(level), session.parse(), unhex(line))
    else {
        return;
    };
    let job = Job {
        level,
        all: all == "1",
        session,
        line,
    };
    let _ = JOB.set((job, HSTRING::from(name.as_str())));
    let Some((_, name)) = JOB.get() else {
        return;
    };
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(name.as_ptr().cast_mut()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table ends with an empty entry and outlives the call.
    let _ = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
}

fn own_token() -> windows::core::Result<Owned> {
    let mut token = HANDLE::default();
    // SAFETY: this process's own token.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut token) }?;
    Ok(Owned(token))
}

fn switch_on(token: &Owned, name: PCWSTR) -> windows::core::Result<()> {
    let mut id = LUID::default();
    // SAFETY: a constant name and a valid output.
    unsafe { LookupPrivilegeValueW(PCWSTR::null(), name, &mut id) }?;
    let one = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES {
            Luid: id,
            Attributes: SE_PRIVILEGE_ENABLED,
        }],
    };
    // SAFETY: the structure is complete.
    unsafe { AdjustTokenPrivileges(token.0, false, Some(&one), 0, None, None) }
}

/// Switch on every privilege the token holds.
fn switch_on_all(token: &Owned) -> windows::core::Result<()> {
    // u64 keeps the structure aligned.
    let mut buffer = [0u64; 256];
    let mut needed = 0;
    // SAFETY: the buffer is as long as the size given.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenPrivileges,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut needed,
        )
    }?;
    let held = buffer.as_mut_ptr().cast::<TOKEN_PRIVILEGES>();
    // SAFETY: Windows wrote a count and that many entries into the buffer.
    unsafe {
        let count = (*held).PrivilegeCount as usize;
        let first = (&raw mut (*held).Privileges).cast::<LUID_AND_ATTRIBUTES>();
        for at in 0..count {
            (*first.add(at)).Attributes = SE_PRIVILEGE_ENABLED;
        }
        AdjustTokenPrivileges(token.0, false, Some(held), 0, None, None)
    }
}

/// The process of the TrustedInstaller service, started if it was not running.
fn trusted_installer() -> windows::core::Result<u32> {
    // SAFETY: the local service manager.
    let manager =
        Service(unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) }?);
    // SAFETY: a constant name.
    let service = Service(unsafe {
        OpenServiceW(
            manager.0,
            w!("TrustedInstaller"),
            SERVICE_QUERY_STATUS | SERVICE_START,
        )
    }?);
    for attempt in 0..100 {
        let mut status = SERVICE_STATUS_PROCESS::default();
        let mut needed = 0;
        // SAFETY: the buffer is the structure's own bytes.
        unsafe {
            QueryServiceStatusEx(
                service.0,
                SC_STATUS_PROCESS_INFO,
                Some(std::slice::from_raw_parts_mut(
                    (&raw mut status).cast::<u8>(),
                    size_of::<SERVICE_STATUS_PROCESS>(),
                )),
                &mut needed,
            )
        }?;
        if status.dwCurrentState == SERVICE_RUNNING && status.dwProcessId != 0 {
            return Ok(status.dwProcessId);
        }
        if attempt == 0 {
            // SAFETY: the service is open. Already starting is fine.
            let _ = unsafe { StartServiceW(service.0, None) };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(windows::core::Error::from_hresult(
        windows::Win32::Foundation::ERROR_SERVICE_REQUEST_TIMEOUT.to_hresult(),
    ))
}

fn launch(job: &Job) -> windows::core::Result<()> {
    let own = own_token()?;
    for name in [
        w!("SeDebugPrivilege"),
        w!("SeAssignPrimaryTokenPrivilege"),
        w!("SeIncreaseQuotaPrivilege"),
        w!("SeTcbPrivilege"),
    ] {
        let _ = switch_on(&own, name);
    }
    let source = match job.level {
        Level::System => own,
        Level::TrustedInstaller => {
            let pid = trusted_installer()?;
            // SAFETY: asks only to look; closed when dropped.
            let process =
                Owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }?);
            let mut token = HANDLE::default();
            // SAFETY: a valid output.
            unsafe {
                OpenProcessToken(
                    process.0,
                    TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY,
                    &mut token,
                )
            }?;
            Owned(token)
        }
    };
    let mut copy = HANDLE::default();
    // SAFETY: the source token is open and `copy` a valid output.
    unsafe {
        DuplicateTokenEx(
            source.0,
            TOKEN_ALL_ACCESS,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut copy,
        )
    }?;
    let token = Owned(copy);
    // On the desktop of whoever asked, not the hidden one services use.
    // SAFETY: the value is as long as the size given.
    unsafe {
        SetTokenInformation(
            token.0,
            TokenSessionId,
            (&raw const job.session).cast(),
            size_of::<u32>() as u32,
        )
    }?;
    if job.all {
        switch_on_all(&token)?;
    }
    let (program, arguments) = crate::win::tools::split(&job.line);
    let mut command: Vec<u16> = format!("\"{program}\" {arguments}")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut desktop: Vec<u16> = "winsta0\\default\0".encode_utf16().collect();
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        lpDesktop: PWSTR(desktop.as_mut_ptr()),
        ..Default::default()
    };
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: both strings are terminated and live for the call.
    unsafe {
        CreateProcessAsUserW(
            Some(token.0),
            PCWSTR::null(),
            Some(PWSTR(command.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_NEW_CONSOLE | CREATE_UNICODE_ENVIRONMENT,
            None,
            PCWSTR::null(),
            &startup,
            &mut made,
        )
    }?;
    drop(Owned(made.hProcess));
    drop(Owned(made.hThread));
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_command_survives_the_trip_to_the_helper() {
        let line = r#""C:\Program Files\x.exe" /a "b c" é"#;
        assert_eq!(super::unhex(&super::hex(line)).as_deref(), Some(line));
        assert_eq!(super::unhex("zz"), None);
    }
}

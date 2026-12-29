//! Windows services, and the ones Conn refuses to touch.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    Stopped,
    Paused,
    /// Starting or stopping.
    Changing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Automatic,
    Manual,
    Disabled,
    /// Drivers and values Windows does not say.
    Other,
}

impl Start {
    pub fn name(self) -> &'static str {
        match self {
            Start::Automatic => "Automatic",
            Start::Manual => "Manual",
            Start::Disabled => "Disabled",
            Start::Other => "Unknown",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Service {
    /// The short name Windows uses.
    pub name: String,
    pub display: String,
    pub state: State,
    pub pid: u32,
    pub start: Start,
    /// The command Windows runs for it.
    pub path: String,
    pub locked: bool,
}

/// Stopping one of these can blue screen the PC, sign you out, cut off the
/// screen or network, or switch off protection.
const LOCKED: &[&str] = &[
    "appinfo",
    "audioendpointbuilder",
    "bfe",
    "brokerinfrastructure",
    "coremessagingregistrar",
    "cryptsvc",
    "dcomlaunch",
    "dhcp",
    "dnscache",
    "eventlog",
    "gpsvc",
    "lsm",
    "mpssvc",
    "nsi",
    "plugplay",
    "power",
    "profsvc",
    "rpceptmapper",
    "rpcss",
    "samss",
    "schedule",
    "securityhealthservice",
    "sense",
    "systemeventsbroker",
    "trustedinstaller",
    "usermanager",
    "wdnissvc",
    "windefend",
    "winmgmt",
    "wscsvc",
];

/// Anti-cheat services. Touching one can get a game account banned.
const ANTI_CHEAT: &[&str] = &[
    "beservice",
    "easyanticheat",
    "easyanticheat_eos",
    "vgc",
    "vgk",
];

pub fn locked(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    LOCKED.contains(&name.as_str()) || ANTI_CHEAT.contains(&name.as_str())
}

/// What to do to a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    Restart,
    SetStart(Start),
    Delete,
}

/// Only a service that another company installed may be deleted. Windows' own
/// live in the Windows folder, and deleting one can stop the PC from starting.
pub fn deletable(name: &str, path: &str, windows: &str) -> bool {
    if locked(name) {
        return false;
    }
    let path = path.trim().trim_start_matches('"').to_ascii_lowercase();
    let windows = windows.trim_end_matches('\\').to_ascii_lowercase();
    !(path.is_empty()
        || windows.is_empty()
        || path.starts_with(&windows)
        || path.starts_with(r"\??\")
        || path.starts_with(r"\systemroot")
        || path.starts_with("%systemroot%")
        || path.starts_with("%windir%")
        || path.starts_with("system32"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protection_and_anti_cheat_are_locked() {
        assert!(locked("RpcSs"));
        assert!(locked("WinDefend"));
        assert!(locked("EasyAntiCheat"));
        assert!(!locked("Spooler"));
    }

    #[test]
    fn only_other_companies_services_can_be_deleted() {
        let windows = r"C:\Windows";
        let can = |path| deletable("thing", path, windows);
        assert!(can(r#""C:\Program Files\Thing\thing.exe" --run"#));
        assert!(!can(r"C:\WINDOWS\system32\svchost.exe -k netsvcs"));
        assert!(!can(r"%SystemRoot%\System32\spoolsv.exe"));
        assert!(!can(r"\SystemRoot\System32\drivers\x.sys"));
        assert!(!can(""));
        assert!(!deletable("WinDefend", r"C:\Program Files\x.exe", windows));
    }
}

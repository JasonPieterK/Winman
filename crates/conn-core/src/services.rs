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
}

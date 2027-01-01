//! Windows services.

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

/// Whether another company installed it: Windows' own live in its folder.
pub fn third_party(path: &str, windows: &str) -> bool {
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
    fn windows_own_services_are_told_apart() {
        let windows = r"C:\Windows";
        let other = |path| third_party(path, windows);
        assert!(other(r#""C:\Program Files\Thing\thing.exe" --run"#));
        assert!(!other(r"C:\WINDOWS\system32\svchost.exe -k netsvcs"));
        assert!(!other(r"%SystemRoot%\System32\spoolsv.exe"));
        assert!(!other(""));
    }
}

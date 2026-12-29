//! Programs that start with Windows.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The current user's Run key.
    UserRun,
    /// The all users Run key.
    MachineRun,
    /// The all users Run key for 32 bit programs.
    MachineRun32,
    UserFolder,
    CommonFolder,
    /// A task that runs at sign in or at start up.
    Task,
    /// A Store app that asked to start at sign in.
    Store,
}

impl Place {
    pub fn name(self) -> &'static str {
        match self {
            Place::UserRun => "Registry, you",
            Place::MachineRun => "Registry, all users",
            Place::MachineRun32 => "Registry, all users, 32 bit",
            Place::UserFolder => "Startup folder, you",
            Place::CommonFolder => "Startup folder, all users",
            Place::Task => "Scheduled task",
            Place::Store => "Store app",
        }
    }

    /// Changing it needs administrator rights.
    pub fn all_users(self) -> bool {
        matches!(
            self,
            Place::MachineRun | Place::MachineRun32 | Place::CommonFolder
        )
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    /// What Windows calls it: a value name, a file name, a task path or a
    /// package and task.
    pub name: String,
    /// What to show.
    pub title: String,
    pub command: String,
    pub place: Place,
    pub enabled: bool,
    /// The program it points at is gone.
    pub broken: bool,
    /// Part of Windows. Shown, never changed.
    pub locked: bool,
}

impl Item {
    /// A Store app's entry belongs to the app; uninstalling removes it.
    pub fn deletable(&self) -> bool {
        !self.locked && self.place != Place::Store
    }
}

/// The program file in a start command, with `%VARIABLES%` filled in.
/// `None` when the command does not name a full path, so nothing can be said
/// about whether it is there.
pub fn program(command: &str, variable: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut filled = String::new();
    let mut rest = command.trim();
    while let Some(at) = rest.find('%') {
        let Some(length) = rest[at + 1..].find('%') else {
            break;
        };
        filled.push_str(&rest[..at]);
        filled.push_str(&variable(&rest[at + 1..at + 1 + length])?);
        rest = &rest[at + length + 2..];
    }
    filled.push_str(rest);
    let path = if let Some(quoted) = filled.strip_prefix('"') {
        quoted.split('"').next()?
    } else {
        // Without quotes a path may hold spaces, so look for where it ends.
        let lower = filled.to_ascii_lowercase();
        let end = [".exe", ".bat", ".cmd", ".lnk"]
            .iter()
            .filter_map(|kind| {
                lower
                    .match_indices(kind)
                    .map(|(at, _)| at + kind.len())
                    .find(|end| lower[*end..].chars().next().is_none_or(|c| c == ' '))
            })
            .min();
        &filled[..end?]
    };
    let full = path.as_bytes().get(1) == Some(&b':') || path.starts_with(r"\\");
    full.then(|| path.to_owned())
}

/// A readable name from a Store package family name such as
/// `Microsoft.YourPhone_8wekyb3d8bbwe`.
pub fn store_title(family: &str) -> String {
    let name = family.split('_').next().unwrap_or(family);
    name.rsplit('.').next().unwrap_or(name).to_owned()
}

/// Windows notes "on" or "off" in a small binary value beside each entry, the
/// same one Task Manager writes. An odd first byte means off.
pub fn approved(value: Option<&[u8]>) -> bool {
    value
        .and_then(|v| v.first())
        .is_none_or(|first| first & 1 == 0)
}

/// The value to write. Windows keeps the time it was switched off after the
/// flag; zero is accepted.
pub fn approval(enabled: bool) -> [u8; 12] {
    let mut value = [0; 12];
    value[0] = if enabled { 2 } else { 3 };
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_value_means_on() {
        assert!(approved(None));
        assert!(approved(Some(&approval(true))));
        assert!(!approved(Some(&approval(false))));
        assert!(approved(Some(&[6, 0, 0, 0])));
    }

    #[test]
    fn the_program_is_found_in_a_command() {
        let none = |_: &str| None;
        let dir = |name: &str| (name == "windir").then(|| r"C:\Windows".to_owned());
        assert_eq!(
            program(r#""C:\A B\x.exe" -s"#, none).as_deref(),
            Some(r"C:\A B\x.exe")
        );
        assert_eq!(
            program(r"C:\Program Files\y.exe --min", none).as_deref(),
            Some(r"C:\Program Files\y.exe")
        );
        assert_eq!(
            program(r"%windir%\z.exe", dir).as_deref(),
            Some(r"C:\Windows\z.exe")
        );
        assert_eq!(program("rundll32.exe thing", none), None);
        assert_eq!(program(r"%other%\z.exe", dir), None);
        assert_eq!(
            store_title("Microsoft.YourPhone_8wekyb3d8bbwe"),
            "YourPhone"
        );
    }
}

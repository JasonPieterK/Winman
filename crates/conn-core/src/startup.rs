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
}

impl Place {
    pub fn name(self) -> &'static str {
        match self {
            Place::UserRun => "Registry, you",
            Place::MachineRun => "Registry, all users",
            Place::MachineRun32 => "Registry, all users, 32 bit",
            Place::UserFolder => "Startup folder, you",
            Place::CommonFolder => "Startup folder, all users",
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
    pub name: String,
    pub command: String,
    pub place: Place,
    pub enabled: bool,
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
}

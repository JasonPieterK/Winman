//! Changes that outlive a process, saved to disk before they are made.
//!
//! Job limits and priorities end with the program they are set on. A driver
//! setting does not, so it is written here first and undone at the next start.

use std::fs;
use std::io;
use std::path::PathBuf;

/// One persistent change that must be undone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// A frame cap held in an NVIDIA driver profile with this name.
    FrameCapProfile(String),
    /// A frame cap written into the profile a program already had, and the
    /// limit that was there before.
    FrameCapSetting { exe: String, before: Option<u32> },
}

impl Entry {
    fn to_line(&self) -> String {
        match self {
            Self::FrameCapProfile(name) => format!("framecap\t{name}"),
            Self::FrameCapSetting { exe, before } => {
                let before = before.map_or_else(|| "-".to_owned(), |fps| fps.to_string());
                format!("fpsset\t{before}\t{exe}")
            }
        }
    }

    fn parse(line: &str) -> Option<Self> {
        match line.split_once('\t')? {
            ("framecap", name) if !name.is_empty() => Some(Self::FrameCapProfile(name.to_owned())),
            ("fpsset", rest) => {
                let (before, exe) = rest.split_once('\t')?;
                (!exe.is_empty()).then(|| Self::FrameCapSetting {
                    exe: exe.to_owned(),
                    before: before.parse().ok(),
                })
            }
            _ => None,
        }
    }
}

/// Where Conn keeps its files. `CONN_DATA` moves it, so that the self test
/// cannot touch the real app's lists.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("CONN_DATA") {
        return PathBuf::from(dir);
    }
    std::env::var_os("LOCALAPPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("Conn")
}

/// The restore list, one entry per line in a small text file.
#[derive(Debug, Clone)]
pub struct RestoreList {
    path: PathBuf,
}

impl RestoreList {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// The list in the user's local app data folder.
    pub fn default_location() -> Self {
        Self::new(data_dir().join("restore.txt"))
    }

    pub fn entries(&self) -> io::Result<Vec<Entry>> {
        match fs::read_to_string(&self.path) {
            Ok(text) => Ok(text.lines().filter_map(Entry::parse).collect()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// Record a change. Call this before making it.
    pub fn add(&self, entry: Entry) -> io::Result<()> {
        let mut all = self.entries()?;
        if !all.contains(&entry) {
            all.push(entry);
        }
        self.write(&all)
    }

    /// Forget a change. Call this after it was undone.
    pub fn remove(&self, entry: &Entry) -> io::Result<()> {
        let mut all = self.entries()?;
        all.retain(|e| e != entry);
        self.write(&all)
    }

    fn write(&self, entries: &[Entry]) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text: String = entries.iter().map(|e| e.to_line() + "\n").collect();
        let tmp = self.path.with_extension("tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &self.path)
    }

    /// Undo one saved change. It stays on the list until [`Self::remove`].
    #[cfg(windows)]
    pub fn undo(&self, entry: &Entry) -> Result<(), String> {
        match entry {
            Entry::FrameCapProfile(name) => crate::nvapi::remove_profile(name)
                .map_err(|e| format!("frame cap profile '{name}': {e}")),
            Entry::FrameCapSetting { exe, before } => crate::nvapi::restore_existing(exe, *before)
                .map_err(|e| format!("frame cap of {exe}: {e}")),
        }
    }

    /// Undo every saved change. Returns what could not be undone.
    #[cfg(windows)]
    pub fn restore_all(&self) -> Vec<String> {
        let entries = match self.entries() {
            Ok(e) => e,
            Err(e) => return vec![format!("cannot read the restore list: {e}")],
        };
        let mut failed = Vec::new();
        for entry in entries {
            match self.undo(&entry) {
                Ok(()) => {
                    if let Err(e) = self.remove(&entry) {
                        failed.push(format!("restore list not updated: {e}"));
                    }
                }
                Err(e) => failed.push(e),
            }
        }
        failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_list(tag: &str) -> RestoreList {
        let dir = std::env::temp_dir().join(format!("conn-restore-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        RestoreList::new(dir.join("restore.txt"))
    }

    #[test]
    fn missing_file_is_empty() {
        assert!(temp_list("missing").entries().unwrap().is_empty());
    }

    #[test]
    fn add_is_saved_once_and_removed() {
        let list = temp_list("add");
        let entry = Entry::FrameCapProfile("Conn proof test".into());
        list.add(entry.clone()).unwrap();
        list.add(entry.clone()).unwrap();
        assert_eq!(list.entries().unwrap(), vec![entry.clone()]);
        list.remove(&entry).unwrap();
        assert!(list.entries().unwrap().is_empty());
    }

    #[test]
    fn unknown_lines_are_ignored() {
        assert_eq!(Entry::parse("something\telse"), None);
        assert_eq!(Entry::parse("framecap\t"), None);
        assert_eq!(Entry::parse(""), None);
    }
}

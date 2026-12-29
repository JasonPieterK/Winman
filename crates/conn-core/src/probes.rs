//! Hardware questions that can crash or hang a PC with a bad driver. Conn
//! notes each one while it runs. A note left behind means Conn died asking,
//! so that question is not asked again until the user says so.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

const RUNNING: &str = "probing.txt";
const SKIPPED: &str = "skipped-probes.txt";

pub struct Probes {
    folder: PathBuf,
    skipped: BTreeSet<String>,
}

impl Probes {
    /// `alive` says whether another copy of Conn, by its id, is still running
    /// and so may still be in the middle of its question.
    pub fn open(folder: PathBuf, alive: impl Fn(u32) -> bool) -> Self {
        let mut skipped: BTreeSet<String> = fs::read_to_string(folder.join(SKIPPED))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect();
        let note = fs::read_to_string(folder.join(RUNNING)).unwrap_or_default();
        if let Some((pid, name)) = note.trim().split_once(' ')
            && pid.parse().is_ok_and(|pid| !alive(pid))
        {
            skipped.insert(name.to_owned());
            let _ = fs::remove_file(folder.join(RUNNING));
        }
        let probes = Self { folder, skipped };
        probes.save();
        probes
    }

    /// Ask, unless asking this once ended badly.
    pub fn run<T>(&self, name: &str, ask: impl FnOnce() -> T) -> Option<T> {
        if self.skipped.contains(name) {
            return None;
        }
        let note = self.folder.join(RUNNING);
        let _ = fs::create_dir_all(&self.folder);
        let _ = fs::write(&note, format!("{} {name}", std::process::id()));
        let answer = ask();
        let _ = fs::remove_file(note);
        Some(answer)
    }

    pub fn skipped(&self) -> Vec<String> {
        self.skipped.iter().cloned().collect()
    }

    /// Ask everything again.
    pub fn retry(&mut self) {
        self.skipped.clear();
        self.save();
    }

    fn save(&self) {
        let file = self.folder.join(SKIPPED);
        if self.skipped.is_empty() {
            let _ = fs::remove_file(file);
        } else {
            let lines: Vec<&str> = self.skipped.iter().map(String::as_str).collect();
            let _ = fs::create_dir_all(&self.folder);
            let _ = fs::write(file, lines.join("\n"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_that_killed_conn_is_not_asked_again() {
        let folder = std::env::temp_dir().join(format!("conn-probes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(RUNNING), "7 drive C").unwrap();
        // While that copy still runs, its question is only in progress.
        assert!(Probes::open(folder.clone(), |_| true).skipped().is_empty());
        let mut probes = Probes::open(folder.clone(), |_| false);
        assert_eq!(probes.skipped(), ["drive C"]);
        assert_eq!(probes.run("drive C", || 1), None);
        assert_eq!(probes.run("drive D", || 2), Some(2));
        assert_eq!(Probes::open(folder.clone(), |_| false).skipped().len(), 1);
        probes.retry();
        assert_eq!(probes.run("drive C", || 3), Some(3));
        let _ = fs::remove_dir_all(folder);
    }
}

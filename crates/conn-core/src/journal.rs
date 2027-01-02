//! What each program was like before Conn touched it, saved before the change.
//!
//! ALL OFF reads this file, also in a later run of Conn.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Values a program had before the first change. `None` was never changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Original {
    pub pid: u32,
    /// Start time, so a reused process id is not mistaken for this program.
    pub started: u64,
    pub class: Option<usize>,
    pub affinity: Option<u64>,
    pub efficiency: Option<bool>,
    pub ram_low: bool,
    pub io: Option<u32>,
    pub ram_loaded: bool,
    /// Paused by your own Pause.
    pub paused: bool,
    /// Paused in bursts by a graphics or download limit.
    pub burst: bool,
    /// The Windows GPU priority class.
    pub gpu: Option<i32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Journal {
    /// Names of the job objects that hold limits.
    pub jobs: Vec<String>,
    pub programs: Vec<Original>,
    /// The graphics power limit that was on before Conn lowered it, in mW.
    pub gpu_power: Option<u32>,
    /// The graphics clock offset that was on before Conn lowered it, in kHz.
    pub gpu_clock: Option<i32>,
    /// The power plan and its two processor ceilings, plugged in and on
    /// battery, from before Conn lowered them.
    pub cpu_max: Option<(u128, u32, u32)>,
    /// The power plan that was on before Conn switched.
    pub plan: Option<u128>,
}

fn opt<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(|| "-".to_owned(), |v| v.to_string())
}

impl Journal {
    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
            && self.programs.is_empty()
            && self.gpu_power.is_none()
            && self.gpu_clock.is_none()
            && self.cpu_max.is_none()
            && self.plan.is_none()
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for job in &self.jobs {
            out += &format!("job\t{job}\n");
        }
        if let Some(offset) = self.gpu_clock {
            out += &format!("clock\t{offset}\n");
        }
        if let Some(limit) = self.gpu_power {
            out += &format!("power\t{limit}\n");
        }
        if let Some((plan, plugged, battery)) = self.cpu_max {
            out += &format!("cpumax\t{plan:032x}\t{plugged}\t{battery}\n");
        }
        if let Some(plan) = self.plan {
            out += &format!("plan\t{plan:032x}\n");
        }
        for p in &self.programs {
            out += &format!(
                "proc\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                p.pid,
                p.started,
                opt(p.class),
                opt(p.affinity),
                opt(p.efficiency.map(u8::from)),
                u8::from(p.ram_low),
                opt(p.io),
                u8::from(p.ram_loaded),
                u8::from(p.paused),
                opt(p.gpu),
                u8::from(p.burst),
            );
        }
        out
    }

    pub fn parse(text: &str) -> Self {
        let mut journal = Self::default();
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            match f.as_slice() {
                ["job", name] if !name.is_empty() => journal.jobs.push((*name).to_owned()),
                ["plan", plan] => journal.plan = u128::from_str_radix(plan, 16).ok(),
                ["power", limit] => journal.gpu_power = limit.parse().ok(),
                ["clock", offset] => journal.gpu_clock = offset.parse().ok(),
                ["cpumax", plan, plugged, battery] => {
                    if let (Ok(plan), Ok(plugged), Ok(battery)) = (
                        u128::from_str_radix(plan, 16),
                        plugged.parse(),
                        battery.parse(),
                    ) {
                        journal.cpu_max = Some((plan, plugged, battery));
                    }
                }
                [
                    "proc",
                    pid,
                    started,
                    class,
                    affinity,
                    eff,
                    ram_low,
                    io,
                    loaded,
                    paused,
                    later @ ..,
                ] => {
                    let (Ok(pid), Ok(started)) = (pid.parse(), started.parse()) else {
                        continue;
                    };
                    journal.programs.push(Original {
                        pid,
                        started,
                        class: class.parse().ok(),
                        affinity: affinity.parse().ok(),
                        efficiency: eff.parse::<u8>().ok().map(|v| v != 0),
                        ram_low: *ram_low == "1",
                        io: io.parse().ok(),
                        ram_loaded: *loaded == "1",
                        paused: *paused == "1",
                        burst: later.get(1) == Some(&"1"),
                        // Files from the first build have no GPU column.
                        gpu: later.first().and_then(|g| g.parse().ok()),
                    });
                }
                _ => {}
            }
        }
        journal
    }

    pub fn default_location() -> PathBuf {
        data_dir().join("journal.txt")
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, self.to_text())?;
        fs::rename(&tmp, path)
    }
}

/// Where Conn keeps its files.
pub fn data_dir() -> PathBuf {
    // Moved by the self test, so that it cannot touch the real app's files.
    if let Some(dir) = std::env::var_os("CONN_DATA") {
        return PathBuf::from(dir);
    }
    std::env::var_os("LOCALAPPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("Conn")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let journal = Journal {
            gpu_power: Some(250_000),
            plan: Some(7),
            gpu_clock: Some(-200_000),
            cpu_max: Some((0x381b4222, 100, 90)),
            jobs: vec!["Local\\Conn-1-chrome.exe".to_owned()],
            programs: vec![Original {
                pid: 42,
                started: 9000,
                class: Some(2),
                affinity: None,
                efficiency: Some(false),
                ram_low: true,
                io: Some(2),
                ram_loaded: false,
                paused: true,
                burst: true,
                gpu: Some(2),
            }],
        };
        assert_eq!(Journal::parse(&journal.to_text()), journal);
    }

    #[test]
    fn a_first_build_line_still_reads() {
        let old = Journal::parse("proc\t7\t9\t2\t-\t-\t0\t-\t0\t0\n");
        assert_eq!(old.programs.len(), 1);
        assert_eq!(old.programs[0].gpu, None);
    }

    #[test]
    fn junk_is_ignored() {
        assert!(Journal::parse("nope\nproc\tx\ty\njob\t\n").is_empty());
    }
}

//! One line of readings every few seconds, kept for thirty days. After a day
//! the lines are merged to one every five minutes, so the file stays small.
//!
//! It only records while Conn is open.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// Seconds between records.
pub const EVERY: u64 = 5;
/// How long records are kept, in seconds.
pub const KEEP: u64 = 30 * 24 * 60 * 60;
/// How long every record is kept before merging.
pub const FINE: u64 = 24 * 60 * 60;
/// The seconds one merged record stands for.
pub const MERGED: u64 = 5 * 60;
/// The busiest apps noted in each record.
pub const TOP: usize = 20;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Record {
    /// Seconds since 1970.
    pub time: u64,
    /// Percent.
    pub cpu: f32,
    pub gpu: f32,
    /// Bytes.
    pub ram: u64,
    pub vram: u64,
    /// Bytes per second.
    pub disk: u64,
    pub net: u64,
    /// The busiest apps: name and CPU percent.
    pub top: Vec<(Arc<str>, f32)>,
    /// The processor's power, where the PC has a meter.
    pub watts: Option<f32>,
    /// The highest processor and graphics percent seen between two records.
    pub peaks: Option<(f32, f32)>,
    /// The biggest apps in each reading except the processor, which `top`
    /// holds: graphics percent, memory bytes, graphics memory bytes, disk and
    /// network bytes per second.
    pub by_app: [Vec<(Arc<str>, f32)>; 5],
}

/// One copy of each app's name, shared by all the records that note it. Weeks
/// of records name the same few apps hundreds of thousands of times.
pub fn intern(text: &str) -> Arc<str> {
    static NAMES: Mutex<BTreeSet<Arc<str>>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = names.get(text) {
        return known.clone();
    }
    let new: Arc<str> = text.into();
    names.insert(new.clone());
    new
}

/// The most apps noted for each reading in `by_app`. Only apps big enough to
/// see on a graph are noted, so most records stay far under it.
pub const PARTS: usize = 30;

/// Marks the pair that holds the power, among the app pairs.
const WATTS: &str = "\u{1}W";
/// Mark the pairs that hold the peaks.
const PEAK_CPU: &str = "\u{1}C";
const PEAK_GPU: &str = "\u{1}G";

impl Record {
    pub fn to_line(&self) -> String {
        let mut line = format!(
            "{}\t{:.1}\t{:.1}\t{}\t{}\t{}\t{}",
            self.time, self.cpu, self.gpu, self.ram, self.vram, self.disk, self.net
        );
        if let Some(watts) = self.watts {
            line += &format!("\t{WATTS}\t{watts:.1}");
        }
        if let Some((cpu, gpu)) = self.peaks {
            line += &format!("\t{PEAK_CPU}\t{cpu:.1}\t{PEAK_GPU}\t{gpu:.1}");
        }
        let clean = |name: &str| name.replace(['\t', '\n', '\u{1}'], " ");
        for (name, cpu) in &self.top {
            line += &format!("\t{}\t{cpu:.1}", clean(name));
        }
        // Marked with the reading's number, so that they are not apps of `top`.
        for (kind, apps) in self.by_app.iter().enumerate() {
            for (name, v) in apps {
                let digits = usize::from(kind == 0);
                line += &format!("\t\u{1}{kind}{}\t{v:.digits$}", clean(name));
            }
        }
        line
    }

    pub fn parse(line: &str) -> Option<Self> {
        let mut f = line.split('\t');
        let mut record = Record {
            time: f.next()?.parse().ok()?,
            cpu: f.next()?.parse().ok()?,
            gpu: f.next()?.parse().ok()?,
            ram: f.next()?.parse().ok()?,
            vram: f.next()?.parse().ok()?,
            disk: f.next()?.parse().ok()?,
            net: f.next()?.parse().ok()?,
            top: Vec::new(),
            watts: None,
            peaks: None,
            by_app: Default::default(),
        };
        while let (Some(name), Some(cpu)) = (f.next(), f.next()) {
            if name == WATTS {
                record.watts = Some(cpu.parse().ok()?);
            } else if name == PEAK_CPU {
                record.peaks.get_or_insert_default().0 = cpu.parse().ok()?;
            } else if name == PEAK_GPU {
                record.peaks.get_or_insert_default().1 = cpu.parse().ok()?;
            } else if let Some(marked) = name.strip_prefix('\u{1}') {
                let mut marked = marked.chars();
                let kind = marked.next().and_then(|c| c.to_digit(10));
                if let Some(apps) = kind.and_then(|k| record.by_app.get_mut(k as usize)) {
                    apps.push((intern(marked.as_str()), cpu.parse().ok()?));
                }
            } else {
                record.top.push((intern(name), cpu.parse().ok()?));
            }
        }
        // Weeks of records stay in memory, so none keeps room to grow.
        record.top.shrink_to_fit();
        record.by_app.iter_mut().for_each(Vec::shrink_to_fit);
        Some(record)
    }
}

pub fn default_location() -> PathBuf {
    crate::journal::data_dir().join("history.tsv")
}

/// How long to keep, in seconds, for a chosen number of days. 0 is 30 days.
pub fn keep_for(days: u32) -> u64 {
    match days {
        0 => KEEP,
        days => u64::from(days.min(366)) * 24 * 60 * 60,
    }
}

/// Records no older than `keep` seconds before `now`, oldest first.
pub fn load(path: &Path, now: u64, keep: u64) -> Vec<Record> {
    let records = fs::read_to_string(path).map_or_else(
        |_| Vec::new(),
        |text| text.lines().filter_map(Record::parse).collect(),
    );
    thin(records, now, keep)
}

/// Drop what is too old, and of records over a day old keep the busiest of
/// each five minutes.
pub fn thin(records: Vec<Record>, now: u64, keep: u64) -> Vec<Record> {
    let mut kept: Vec<Record> = Vec::with_capacity(records.len());
    for record in records {
        if record.time + keep < now {
            continue;
        }
        if record.time + FINE < now
            && let Some(last) = kept.last_mut()
            && last.time / MERGED == record.time / MERGED
        {
            let peak = |r: &Record| r.peaks.unwrap_or((r.cpu, r.gpu));
            let (a, b) = (peak(last), peak(&record));
            if record.cpu > last.cpu {
                *last = record;
            }
            last.peaks = Some((a.0.max(b.0), a.1.max(b.1)));
            continue;
        }
        kept.push(record);
    }
    kept
}

pub fn append(path: &Path, record: &Record) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{}", record.to_line())
}

/// Write the file again with only these records, to drop old lines.
pub fn rewrite(path: &Path, records: &[Record]) -> io::Result<()> {
    let text: String = records.iter().map(|r| r.to_line() + "\n").collect();
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

/// The history file in a chosen folder. Empty is Conn's own.
pub fn location(folder: &str) -> PathBuf {
    if folder.trim().is_empty() {
        default_location()
    } else {
        Path::new(folder.trim()).join("history.tsv")
    }
}

/// Apps noted in each record for a chosen number. 0 is 20, and `ALL` is
/// every app that used the processor.
pub fn top_for(top: u32) -> usize {
    match top {
        0 => TOP,
        ALL => usize::MAX,
        top => top.min(100) as usize,
    }
}

/// The choice that notes every app.
pub const ALL: u32 = u32::MAX;

/// Drop the oldest records until the file they make is at most `bytes`.
/// 0 means no limit.
pub fn fit(mut records: Vec<Record>, bytes: u64) -> Vec<Record> {
    if bytes == 0 {
        return records;
    }
    let mut size = 0u64;
    // Count from the newest until the limit is reached.
    let kept = records
        .iter()
        .rev()
        .take_while(|r| {
            size += r.to_line().len() as u64 + 1;
            size <= bytes
        })
        .count();
    records.drain(..records.len() - kept);
    records
}

/// A stretch where a reading stayed high.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    pub from: u64,
    pub to: u64,
    /// The highest percent in it.
    pub peak: f32,
}

/// The stretches of at least `least` seconds where `read` gave 90 percent or
/// more, with no gap between records longer than a merged record.
pub fn stretches(records: &[Record], least: u64, read: impl Fn(&Record) -> f32) -> Vec<Stretch> {
    let mut found = Vec::new();
    let mut open: Option<Stretch> = None;
    let close = |open: &mut Option<Stretch>, found: &mut Vec<Stretch>| {
        if let Some(s) = open.take()
            && s.to - s.from >= least
        {
            found.push(s);
        }
    };
    for r in records {
        let value = read(r);
        if open.is_some_and(|s| r.time > s.to + MERGED) {
            close(&mut open, &mut found);
        }
        if value >= 90.0 {
            let s = open.get_or_insert(Stretch {
                from: r.time,
                to: r.time,
                peak: value,
            });
            s.to = r.time;
            s.peak = s.peak.max(value);
        } else {
            close(&mut open, &mut found);
        }
    }
    close(&mut open, &mut found);
    found
}

/// Something that happened, shown on the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub time: u64,
    pub words: String,
}

/// The events file that goes with a history file.
pub fn notes_location(history: &Path) -> PathBuf {
    history.with_file_name("history-events.tsv")
}

pub fn load_notes(path: &Path, now: u64, keep: u64) -> Vec<Note> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let (time, words) = line.split_once('\t')?;
            Some(Note {
                time: time.parse().ok()?,
                words: words.to_owned(),
            })
        })
        .filter(|note| note.time + keep >= now)
        .collect()
}

pub fn append_note(path: &Path, note: &Note) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let words = note.words.replace(['\t', '\n', '\r'], " ");
    writeln!(file, "{}\t{words}", note.time)
}

/// Take a history file and its events to another folder.
pub fn relocate(from: &Path, to: &Path) -> io::Result<()> {
    if from == to {
        return Ok(());
    }
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    for (from, to) in [
        (from.to_path_buf(), to.to_path_buf()),
        (notes_location(from), notes_location(to)),
    ] {
        // A history already there is the one that is kept.
        if from.exists() && !to.exists() {
            fs::copy(&from, &to)?;
            fs::remove_file(from)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_age() {
        let path = std::env::temp_dir().join(format!("conn-history-{}", std::process::id()));
        let _ = fs::remove_file(&path);
        let record = Record {
            time: 1_000_000,
            cpu: 12.5,
            gpu: 3.0,
            ram: 5,
            vram: 6,
            disk: 7,
            net: 8,
            top: vec![(intern("Chrome"), 4.5)],
            watts: Some(42.5),
            peaks: Some((99.0, 12.0)),
            by_app: [
                vec![(intern("Chrome"), 2.5)],
                vec![(intern("Game"), 4096.0)],
                Vec::new(),
                Vec::new(),
                vec![(intern("Chrome"), 900.0)],
            ],
        };
        // A line from an older version still loads.
        let old = Record::parse("5\t1.0\t2.0\t3\t4\t5\t6\tChrome\t1.0").unwrap();
        assert_eq!(old.top.len(), 1);
        assert!(old.by_app.iter().all(Vec::is_empty));
        append(&path, &record).unwrap();
        assert_eq!(load(&path, 1_000_010, KEEP), vec![record]);
        assert!(load(&path, 1_000_000 + KEEP + 1, KEEP).is_empty());
        assert_eq!(load(&path, 1_000_000 + KEEP + 1, keep_for(60)).len(), 1);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn old_records_are_merged_to_the_busiest() {
        let at = |time, cpu| Record {
            time,
            cpu,
            ..Record::default()
        };
        let records = vec![at(3000, 1.0), at(3005, 9.0), at(3010, 2.0), at(3305, 4.0)];
        assert_eq!(thin(records.clone(), 3400, KEEP).len(), 4);
        let thinned = thin(records, 3305 + FINE + 1, KEEP);
        let cpu: Vec<f32> = thinned.iter().map(|r| r.cpu).collect();
        assert_eq!(cpu, [9.0, 4.0]);
    }

    #[test]
    fn high_stretches_are_found_and_the_file_is_capped() {
        let at = |time, cpu| Record {
            time,
            cpu,
            ..Record::default()
        };
        let records: Vec<Record> = [(0, 95.0), (5, 99.0), (40, 91.0), (45, 3.0), (50, 92.0)]
            .map(|(t, c)| at(t, c))
            .to_vec();
        let high = stretches(&records, 30, |r| r.cpu);
        assert_eq!(
            high,
            [Stretch {
                from: 0,
                to: 40,
                peak: 99.0
            }]
        );
        let line = records[4].to_line().len() as u64 + 1;
        assert_eq!(fit(records.clone(), 0).len(), 5);
        let kept = fit(records, line * 2);
        assert_eq!(kept.iter().map(|r| r.time).collect::<Vec<_>>(), [45, 50]);
    }
}

//! One line of readings every few seconds, kept for thirty days. After a day
//! the lines are merged to one every five minutes, so the file stays small.
//!
//! It only records while Conn is open.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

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
    pub top: Vec<(String, f32)>,
    /// The processor's power, where the PC has a meter.
    pub watts: Option<f32>,
}

/// Marks the pair that holds the power, among the app pairs.
const WATTS: &str = "\u{1}W";

impl Record {
    pub fn to_line(&self) -> String {
        let mut line = format!(
            "{}\t{:.1}\t{:.1}\t{}\t{}\t{}\t{}",
            self.time, self.cpu, self.gpu, self.ram, self.vram, self.disk, self.net
        );
        if let Some(watts) = self.watts {
            line += &format!("\t{WATTS}\t{watts:.1}");
        }
        for (name, cpu) in &self.top {
            let name = name.replace(['\t', '\n', '\u{1}'], " ");
            line += &format!("\t{name}\t{cpu:.1}");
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
        };
        while let (Some(name), Some(cpu)) = (f.next(), f.next()) {
            if name == WATTS {
                record.watts = Some(cpu.parse().ok()?);
            } else {
                record.top.push((name.to_owned(), cpu.parse().ok()?));
            }
        }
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
            if record.cpu > last.cpu {
                *last = record;
            }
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

/// Apps noted in each record for a chosen number. 0 is 20.
pub fn top_for(top: u32) -> usize {
    match top {
        0 => TOP,
        top => top.min(100) as usize,
    }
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
            top: vec![("Chrome".to_owned(), 4.5)],
            watts: Some(42.5),
        };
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
}

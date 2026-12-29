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
}

impl Record {
    pub fn to_line(&self) -> String {
        let mut line = format!(
            "{}\t{:.1}\t{:.1}\t{}\t{}\t{}\t{}",
            self.time, self.cpu, self.gpu, self.ram, self.vram, self.disk, self.net
        );
        for (name, cpu) in &self.top {
            let name = name.replace(['\t', '\n'], " ");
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
        };
        while let (Some(name), Some(cpu)) = (f.next(), f.next()) {
            record.top.push((name.to_owned(), cpu.parse().ok()?));
        }
        Some(record)
    }
}

pub fn default_location() -> PathBuf {
    crate::journal::data_dir().join("history.tsv")
}

/// Records no older than `KEEP` before `now`, oldest first.
pub fn load(path: &Path, now: u64) -> Vec<Record> {
    let records = fs::read_to_string(path).map_or_else(
        |_| Vec::new(),
        |text| text.lines().filter_map(Record::parse).collect(),
    );
    thin(records, now)
}

/// Drop what is too old, and of records over a day old keep the busiest of
/// each five minutes.
pub fn thin(records: Vec<Record>, now: u64) -> Vec<Record> {
    let mut kept: Vec<Record> = Vec::with_capacity(records.len());
    for record in records {
        if record.time + KEEP < now {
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
        };
        append(&path, &record).unwrap();
        assert_eq!(load(&path, 1_000_010), vec![record]);
        assert!(load(&path, 1_000_000 + KEEP + 1).is_empty());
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
        assert_eq!(thin(records.clone(), 3400).len(), 4);
        let thinned = thin(records, 3305 + FINE + 1);
        let cpu: Vec<f32> = thinned.iter().map(|r| r.cpu).collect();
        assert_eq!(cpu, [9.0, 4.0]);
    }
}

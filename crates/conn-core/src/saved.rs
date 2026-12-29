//! What Conn remembers between runs: values saved for an app, and the window's
//! own settings.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::journal::data_dir;
use crate::limits::Limits;

/// Values the user saved for one app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub limits: Limits,
    /// Put them on by themselves when the app is seen.
    pub at_start: bool,
}

fn opt<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(|| "-".to_owned(), |v| v.to_string())
}

pub fn apps_to_text(apps: &BTreeMap<String, Saved>) -> String {
    let mut out = String::new();
    for (key, saved) in apps {
        let l = &saved.limits;
        out += &format!(
            "{key}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            l.cpu,
            l.cores,
            l.priority,
            l.gpu,
            u8::from(l.efficiency),
            u8::from(l.ram_low),
            u8::from(l.disk_low),
            opt(l.ram_loaded),
            opt(l.ram_total),
            opt(l.fps),
            opt(l.upload),
            u8::from(saved.at_start),
        );
    }
    out
}

fn app_line(line: &str, cores: usize) -> Option<(String, Saved)> {
    let f: Vec<&str> = line.split('\t').collect();
    let [
        key,
        cpu,
        mask,
        priority,
        gpu,
        efficiency,
        ram_low,
        disk_low,
        loaded,
        total,
        fps,
        upload,
        at_start,
    ] = f[..]
    else {
        return None;
    };
    fn number<T: std::str::FromStr>(s: &str) -> Option<Option<T>> {
        if s == "-" {
            Some(None)
        } else {
            s.parse().ok().map(Some)
        }
    }
    // A paused app is never saved: it would stop the app with no one watching.
    let limits = Limits {
        cpu: cpu.parse().ok()?,
        cores: mask.parse().ok()?,
        priority: priority.parse().ok()?,
        gpu: gpu.parse().ok()?,
        efficiency: efficiency == "1",
        ram_low: ram_low == "1",
        disk_low: disk_low == "1",
        ram_loaded: number(loaded)?,
        ram_total: number(total)?,
        fps: number(fps)?,
        upload: number(upload)?,
        paused: false,
    };
    // A hand-edited file still gets the safety floor.
    let others = key == "*others";
    Some((
        key.to_owned(),
        Saved {
            limits: limits.clamped(others, cores),
            at_start: at_start == "1",
        },
    ))
}

pub fn apps_from_text(text: &str, cores: usize) -> BTreeMap<String, Saved> {
    text.lines().filter_map(|l| app_line(l, cores)).collect()
}

/// The window's own choices.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Settings {
    pub light: bool,
    /// The close button hides Conn beside the clock instead of ending it.
    pub close_to_tray: bool,
    pub on_top: bool,
    /// The page shown first, by name. Empty is Overview.
    pub start_page: String,
    /// Read the processor temperature through the PawnIO driver.
    pub cpu_sensor: bool,
    /// Do not look for updates when Conn starts.
    pub no_update_check: bool,
    /// Also offer test versions.
    pub beta: bool,
    /// A version the user chose not to be told about.
    pub skipped: String,
    /// The Processes page: its view, shown columns and sort order.
    pub view: String,
    pub columns: String,
    pub sort: String,
    pub hide_windows: bool,
    /// Count sizes in thousands, not in 1024s.
    pub decimal: bool,
    /// Show network speed in bits.
    pub bits: bool,
    /// Warn when the processor or memory stays nearly full.
    pub alerts: bool,
    /// Ctrl+Alt+C shows or hides the window.
    pub hotkey: bool,
    /// The user switched the hang guard off: it no longer lets go by itself.
    pub guard_off: bool,
    /// An assistant on this PC may read what Conn reads.
    pub ai_access: bool,
    /// The taskbar monitor's look. Empty is off.
    pub strip: String,
    /// The taskbar monitor sits at the left end, not by the clock.
    pub strip_left: bool,
    /// Where the window was left: left, top, width, height.
    pub bounds: String,
}

impl Settings {
    pub fn to_text(&self) -> String {
        format!(
            "light={}\nclose_to_tray={}\non_top={}\nstart_page={}\ncpu_sensor={}\n\
             no_update_check={}\nbeta={}\nskipped={}\nview={}\ncolumns={}\nsort={}\n\
             hide_windows={}\ndecimal={}\nbits={}\nalerts={}\nhotkey={}\nguard_off={}\nai_access={}\nstrip={}\nstrip_left={}\n\
             bounds={}\n",
            self.light,
            self.close_to_tray,
            self.on_top,
            self.start_page,
            self.cpu_sensor,
            self.no_update_check,
            self.beta,
            self.skipped,
            self.view,
            self.columns,
            self.sort,
            self.hide_windows,
            self.decimal,
            self.bits,
            self.alerts,
            self.hotkey,
            self.guard_off,
            self.ai_access,
            self.strip,
            self.strip_left,
            self.bounds
        )
    }

    pub fn from_text(text: &str) -> Self {
        let mut settings = Self::default();
        for (name, value) in text.lines().filter_map(|l| l.split_once('=')) {
            match name {
                "light" => settings.light = value == "true",
                "close_to_tray" => settings.close_to_tray = value == "true",
                "on_top" => settings.on_top = value == "true",
                "start_page" => settings.start_page = value.to_owned(),
                "cpu_sensor" => settings.cpu_sensor = value == "true",
                "no_update_check" => settings.no_update_check = value == "true",
                "beta" => settings.beta = value == "true",
                "skipped" => value.clone_into(&mut settings.skipped),
                "view" => value.clone_into(&mut settings.view),
                "columns" => value.clone_into(&mut settings.columns),
                "sort" => value.clone_into(&mut settings.sort),
                "hide_windows" => settings.hide_windows = value == "true",
                "decimal" => settings.decimal = value == "true",
                "bits" => settings.bits = value == "true",
                "alerts" => settings.alerts = value == "true",
                "hotkey" => settings.hotkey = value == "true",
                "guard_off" => settings.guard_off = value == "true",
                "ai_access" => settings.ai_access = value == "true",
                "strip" => value.clone_into(&mut settings.strip),
                "strip_left" => settings.strip_left = value == "true",
                "bounds" => value.clone_into(&mut settings.bounds),
                _ => {}
            }
        }
        settings
    }
}

pub fn apps_file() -> PathBuf {
    data_dir().join("saved.tsv")
}

pub fn settings_file() -> PathBuf {
    data_dir().join("settings.txt")
}

/// The settings and every app's saved values in one file, to keep or move.
pub fn backup_to_text(settings: &Settings, apps: &BTreeMap<String, Saved>) -> String {
    format!(
        "[settings]\n{}[apps]\n{}",
        settings.to_text(),
        apps_to_text(apps)
    )
}

/// `None` when the file is not one of Conn's backups.
pub fn from_backup(text: &str, cores: usize) -> Option<(Settings, BTreeMap<String, Saved>)> {
    let (settings, apps) = text.strip_prefix("[settings]")?.split_once("[apps]")?;
    Some((
        Settings::from_text(settings),
        apps_from_text(apps.trim_start_matches(['\r', '\n']), cores),
    ))
}

/// Write a whole file, or leave the old one as it was.
pub fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let next = path.with_extension("new");
    fs::write(&next, text)?;
    fs::rename(&next, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_values_come_back_inside_the_floor() {
        let mut apps = BTreeMap::new();
        apps.insert(
            "game.exe".to_owned(),
            Saved {
                limits: Limits {
                    cpu: 40,
                    gpu: 0,
                    fps: Some(60),
                    paused: true,
                    ..Limits::default()
                },
                at_start: true,
            },
        );
        let back = apps_from_text(&apps_to_text(&apps), 8);
        assert_eq!(back["game.exe"].limits.cpu, 40);
        assert_eq!(back["game.exe"].limits.fps, Some(60));
        assert!(!back["game.exe"].limits.paused);
        assert!(back["game.exe"].at_start);
        let tampered = apps_to_text(&apps).replace("\t40\t", "\t0\t");
        assert!(apps_from_text(&tampered, 8)["game.exe"].limits.cpu >= 1);
        assert!(apps_from_text("nonsense\n", 8).is_empty());
    }

    #[test]
    fn settings_come_back() {
        let settings = Settings {
            light: true,
            close_to_tray: true,
            on_top: false,
            start_page: "Controls".to_owned(),
            cpu_sensor: true,
            no_update_check: true,
            beta: true,
            skipped: "1.2.3".to_owned(),
            view: "Tree".to_owned(),
            columns: "CPU,PID".to_owned(),
            sort: "Memory reversed".to_owned(),
            hide_windows: true,
            decimal: true,
            bits: true,
            alerts: true,
            hotkey: true,
            guard_off: true,
            ai_access: true,
            strip: "Bars".to_owned(),
            strip_left: true,
            bounds: "1,2,3,4".to_owned(),
        };
        assert_eq!(Settings::from_text(&settings.to_text()), settings);
    }

    #[test]
    fn a_backup_reads_back() {
        let settings = Settings {
            light: true,
            columns: "CPU,PID".to_owned(),
            ..Settings::default()
        };
        let apps = BTreeMap::from([(
            "chrome.exe".to_owned(),
            Saved {
                limits: crate::Limits {
                    cpu: 40,
                    ..crate::Limits::default()
                },
                at_start: true,
            },
        )]);
        let text = backup_to_text(&settings, &apps);
        assert_eq!(from_backup(&text, 8), Some((settings, apps)));
        assert!(from_backup("hello", 8).is_none());
    }
}

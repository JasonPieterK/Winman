//! What Conn remembers between runs: values saved for an app, and the window's
//! own settings.

use std::collections::{BTreeMap, BTreeSet};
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

/// The saved values to put on now. Each goes on once each time its app opens:
/// a closed app is forgotten, so its next start counts as new. An app that
/// already has values, in `on`, keeps those. "*others" is always open.
pub fn due(
    saved: &BTreeMap<String, Saved>,
    done: &mut BTreeSet<String>,
    open: &BTreeSet<&str>,
    on: &BTreeMap<String, Limits>,
) -> Vec<(String, Limits)> {
    let there = |key: &str| key == "*others" || open.contains(key);
    done.retain(|key| there(key));
    let mut due = Vec::new();
    for (key, s) in saved {
        if s.at_start && there(key) && done.insert(key.clone()) && !on.contains_key(key) {
            due.push((key.clone(), s.limits.clone()));
        }
    }
    due
}

fn opt<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(|| "-".to_owned(), |v| v.to_string())
}

pub fn apps_to_text(apps: &BTreeMap<String, Saved>) -> String {
    let mut out = String::new();
    for (key, saved) in apps {
        let l = &saved.limits;
        out += &format!(
            "{key}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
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
            opt(l.ram_keep),
            opt(l.gpu_cap),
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
        ref more @ ..,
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
        // Files written before this had no such field.
        ram_keep: number(more.first().copied().unwrap_or("-"))?,
        fps: number(fps)?,
        gpu_cap: number(more.get(1).copied().unwrap_or("-"))?,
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
    /// The version that ran last, for "What's new" once after an update.
    pub seen_version: String,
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
    /// Name binary sizes KiB, MiB and GiB.
    pub iec: bool,
    /// Text size in percent. 0 is the normal size.
    pub text_size: u32,
    /// Graphs redraw only when a new reading arrives.
    pub still: bool,
    /// Seconds between full readings. 0 is 1.
    pub every: u32,
    /// Percent that warns, for the processor and memory. 0 is 90.
    pub warn_cpu: u32,
    pub warn_ram: u32,
    /// Seconds it must stay there. 0 is 30.
    pub warn_hold: u32,
    /// The letter or digit pressed with Ctrl+Alt. Empty is C.
    pub hotkey_key: String,
    /// The hang guard may end the programs it was limiting.
    pub guard_end: bool,
    /// Apps kept at the top, separated by commas.
    pub pins: String,
    /// The user's own words about an app, as `key:note` joined by `|`.
    pub notes: String,
    /// Column widths the user dragged: name=width, separated by commas.
    pub widths: String,
    /// Shade busy cells in the process list.
    pub heat: bool,
    /// Language code. Empty follows Windows.
    pub language: String,
    pub monitor_big: bool,
    pub monitor_locked: bool,
    /// What the icon beside the clock shows. Empty is Conn's own.
    pub tray_look: String,
    /// Where the window was left: left, top, width, height.
    pub bounds: String,
    /// Show memory as a share of the PC's, not as an amount.
    pub percent: bool,
    /// Marks in the process list that are switched off, separated by commas.
    pub marks_off: String,
    /// The details pane: empty shows it for the picked row, `always` or `hidden`.
    pub details_mode: String,
    /// Names of programs kept out of the process list, separated by commas.
    pub hide_rules: String,
    /// Show only the pinned apps.
    pub only_pinned: bool,
    /// End a task without asking first.
    pub no_ask_end: bool,
    /// A program to open folders with. Empty is Explorer.
    pub file_manager: String,
    /// Apps never marked as growing, separated by commas.
    pub ignore_growth: String,
    /// What the box view colours by: empty is CPU, `memory` or `both`.
    pub map_by: String,
    /// Performance devices not listed, separated by `|`.
    pub hidden_devices: String,
    /// Performance devices in the order chosen, separated by `|`.
    pub device_order: String,
    /// The user's names for devices, as `key=name` joined by `|`.
    pub device_names: String,
    /// Apps noted in each history record. 0 is 20.
    pub history_top: u32,
    /// Days of history kept. 0 is 30.
    pub history_days: u32,
    /// Where history is kept. Empty is Conn's folder.
    pub history_folder: String,
    /// The icon beside the clock: empty is a number, `trend`, `share` or `runner`.
    pub tray_style: String,
    /// No icon beside the clock.
    pub tray_hidden: bool,
    /// The small monitor's opacity in percent. 0 is 100.
    pub monitor_opacity: u32,
    /// Clicks pass through the small monitor.
    pub monitor_through: bool,
    /// Readings the small monitor leaves out, separated by commas.
    pub monitor_off: String,
    /// The small monitor is one line.
    pub monitor_strip: bool,
    /// Colour the taskbar monitor's numbers.
    pub strip_accent: bool,
    /// Smaller words in the taskbar monitor.
    pub strip_small: bool,
    /// Seconds between readings while Conn is in the tray. 0 is as in the window.
    pub every_tray: u32,
    /// Seconds between readings while the window is minimized. 0 is as in the window.
    pub every_min: u32,
    /// A click on the icon or taskbar monitor opens the quick panel.
    pub tray_panel: bool,
    /// The small monitor's width: 1 narrow, 2 wide, else normal.
    pub monitor_width: u32,
    /// The small monitor may go behind other windows.
    pub monitor_below: bool,
    /// The small monitor leaves out the readings' names.
    pub monitor_bare: bool,
    /// The small monitor's readings in order, separated by commas.
    pub monitor_order: String,
    /// The taskbar monitor's colour: 1 white, 2 green, 3 blue, else the theme's.
    pub strip_ink: u32,
    /// One decimal in the taskbar monitor's percents.
    pub strip_decimals: bool,
    /// Readings the taskbar monitor leaves out, separated by commas.
    pub strip_off: String,
    /// The most readings shown before the rest become a count. 0 is all.
    pub strip_max: u32,
    /// Draw the window without a graphics card.
    pub software_drawing: bool,
    /// Pages, dialogs and the menu arrive at once.
    pub no_motion: bool,
    /// Windows does not fade the window in and out.
    pub no_window_motion: bool,
    /// A taskbar monitor on every screen.
    pub strip_every: bool,
    /// A percent that warns at once. 0 is off.
    pub warn_critical: u32,
    /// Open again on the page last used.
    pub reopen_page: bool,
    /// The page last used.
    pub last_page: String,
    /// The pages in a row at the top.
    pub nav_top: bool,
    /// Esc also hides the window.
    pub esc_hides: bool,
    /// Plain window colours, no see through layers.
    pub solid: bool,
    /// The parts of Overview that are switched off.
    pub overview_off: String,
    /// No frosted glass: an opaque window. Glass is the default.
    pub no_glass: bool,
    /// The words' font. Empty is Figtree.
    pub font: String,
    /// The day Conn was first opened, counted from 1970.
    pub since: u64,
    /// The one request for a star was shown.
    pub star_asked: bool,
    /// The most the history file may take, in MB. 0 is no limit.
    pub history_mb: u32,
    /// The order of the history's graphs, as their numbers with commas.
    pub lane_order: String,
    /// The history graphs shown tall, one bit each.
    pub lanes_tall: u32,
    /// The width of Performance's device list. 0 is the usual 272.
    pub device_width: u32,
    /// Show the graphics engines in one graph, not one each.
    pub engines_together: bool,
    /// Overview's cards: empty is normal, `small` or `large`.
    pub cards: String,
    /// Hide the status bar at the bottom.
    pub no_status: bool,
    /// Pick cores as a preference (CPU Sets), not as a wall (affinity).
    pub cpu_sets: bool,
}

impl Settings {
    pub fn to_text(&self) -> String {
        let lines: &[(&str, &dyn std::fmt::Display)] = &[
            ("light", &self.light),
            ("close_to_tray", &self.close_to_tray),
            ("on_top", &self.on_top),
            ("start_page", &self.start_page),
            ("cpu_sensor", &self.cpu_sensor),
            ("no_update_check", &self.no_update_check),
            ("beta", &self.beta),
            ("skipped", &self.skipped),
            ("seen_version", &self.seen_version),
            ("view", &self.view),
            ("columns", &self.columns),
            ("sort", &self.sort),
            ("hide_windows", &self.hide_windows),
            ("decimal", &self.decimal),
            ("bits", &self.bits),
            ("alerts", &self.alerts),
            ("hotkey", &self.hotkey),
            ("guard_off", &self.guard_off),
            ("ai_access", &self.ai_access),
            ("strip", &self.strip),
            ("strip_left", &self.strip_left),
            ("bounds", &self.bounds),
            ("iec", &self.iec),
            ("text_size", &self.text_size),
            ("still", &self.still),
            ("every", &self.every),
            ("warn_cpu", &self.warn_cpu),
            ("warn_ram", &self.warn_ram),
            ("warn_hold", &self.warn_hold),
            ("hotkey_key", &self.hotkey_key),
            ("guard_end", &self.guard_end),
            ("pins", &self.pins),
            ("notes", &self.notes),
            ("widths", &self.widths),
            ("heat", &self.heat),
            ("language", &self.language),
            ("monitor_big", &self.monitor_big),
            ("monitor_locked", &self.monitor_locked),
            ("tray_look", &self.tray_look),
            ("percent", &self.percent),
            ("marks_off", &self.marks_off),
            ("details_mode", &self.details_mode),
            ("hide_rules", &self.hide_rules),
            ("only_pinned", &self.only_pinned),
            ("no_ask_end", &self.no_ask_end),
            ("file_manager", &self.file_manager),
            ("ignore_growth", &self.ignore_growth),
            ("map_by", &self.map_by),
            ("hidden_devices", &self.hidden_devices),
            ("device_order", &self.device_order),
            ("device_names", &self.device_names),
            ("history_top", &self.history_top),
            ("history_days", &self.history_days),
            ("history_folder", &self.history_folder),
            ("tray_style", &self.tray_style),
            ("tray_hidden", &self.tray_hidden),
            ("monitor_opacity", &self.monitor_opacity),
            ("monitor_through", &self.monitor_through),
            ("monitor_off", &self.monitor_off),
            ("monitor_strip", &self.monitor_strip),
            ("strip_accent", &self.strip_accent),
            ("strip_small", &self.strip_small),
            ("strip_every", &self.strip_every),
            ("software_drawing", &self.software_drawing),
            ("no_motion", &self.no_motion),
            ("no_window_motion", &self.no_window_motion),
            ("every_tray", &self.every_tray),
            ("every_min", &self.every_min),
            ("tray_panel", &self.tray_panel),
            ("monitor_width", &self.monitor_width),
            ("monitor_below", &self.monitor_below),
            ("monitor_bare", &self.monitor_bare),
            ("monitor_order", &self.monitor_order),
            ("strip_ink", &self.strip_ink),
            ("strip_decimals", &self.strip_decimals),
            ("strip_off", &self.strip_off),
            ("strip_max", &self.strip_max),
            ("warn_critical", &self.warn_critical),
            ("reopen_page", &self.reopen_page),
            ("last_page", &self.last_page),
            ("nav_top", &self.nav_top),
            ("esc_hides", &self.esc_hides),
            ("solid", &self.solid),
            ("overview_off", &self.overview_off),
            ("no_glass", &self.no_glass),
            ("font", &self.font),
            ("since", &self.since),
            ("star_asked", &self.star_asked),
            ("cpu_sets", &self.cpu_sets),
            ("history_mb", &self.history_mb),
            ("lane_order", &self.lane_order),
            ("lanes_tall", &self.lanes_tall),
            ("device_width", &self.device_width),
            ("engines_together", &self.engines_together),
            ("cards", &self.cards),
            ("no_status", &self.no_status),
        ];
        lines
            .iter()
            .map(|(name, value)| format!("{name}={value}\n"))
            .collect()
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
                "seen_version" => value.clone_into(&mut settings.seen_version),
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
                "iec" => settings.iec = value == "true",
                "text_size" => settings.text_size = value.parse().unwrap_or(0),
                "still" => settings.still = value == "true",
                "every" => settings.every = value.parse().unwrap_or(0),
                "warn_cpu" => settings.warn_cpu = value.parse().unwrap_or(0),
                "warn_ram" => settings.warn_ram = value.parse().unwrap_or(0),
                "warn_hold" => settings.warn_hold = value.parse().unwrap_or(0),
                "hotkey_key" => value.clone_into(&mut settings.hotkey_key),
                "guard_end" => settings.guard_end = value == "true",
                "pins" => value.clone_into(&mut settings.pins),
                "notes" => value.clone_into(&mut settings.notes),
                "widths" => value.clone_into(&mut settings.widths),
                "heat" => settings.heat = value == "true",
                "language" => value.clone_into(&mut settings.language),
                "monitor_big" => settings.monitor_big = value == "true",
                "monitor_locked" => settings.monitor_locked = value == "true",
                "tray_look" => value.clone_into(&mut settings.tray_look),
                "percent" => settings.percent = value == "true",
                "marks_off" => value.clone_into(&mut settings.marks_off),
                "details_mode" => value.clone_into(&mut settings.details_mode),
                "hide_rules" => value.clone_into(&mut settings.hide_rules),
                "only_pinned" => settings.only_pinned = value == "true",
                "no_ask_end" => settings.no_ask_end = value == "true",
                "file_manager" => value.clone_into(&mut settings.file_manager),
                "ignore_growth" => value.clone_into(&mut settings.ignore_growth),
                "map_by" => value.clone_into(&mut settings.map_by),
                "hidden_devices" => value.clone_into(&mut settings.hidden_devices),
                "device_order" => value.clone_into(&mut settings.device_order),
                "device_names" => value.clone_into(&mut settings.device_names),
                "history_top" => settings.history_top = value.parse().unwrap_or(0),
                "since" => settings.since = value.parse().unwrap_or(0),
                "star_asked" => settings.star_asked = value == "true",
                "cpu_sets" => settings.cpu_sets = value == "true",
                "history_mb" => settings.history_mb = value.parse().unwrap_or(0),
                "lane_order" => value.clone_into(&mut settings.lane_order),
                "lanes_tall" => settings.lanes_tall = value.parse().unwrap_or(0),
                "device_width" => settings.device_width = value.parse().unwrap_or(0),
                "engines_together" => settings.engines_together = value == "true",
                "cards" => value.clone_into(&mut settings.cards),
                "no_status" => settings.no_status = value == "true",
                "history_days" => settings.history_days = value.parse().unwrap_or(0),
                "history_folder" => value.clone_into(&mut settings.history_folder),
                "tray_style" => value.clone_into(&mut settings.tray_style),
                "tray_hidden" => settings.tray_hidden = value == "true",
                "monitor_opacity" => settings.monitor_opacity = value.parse().unwrap_or(0),
                "monitor_through" => settings.monitor_through = value == "true",
                "monitor_off" => value.clone_into(&mut settings.monitor_off),
                "monitor_strip" => settings.monitor_strip = value == "true",
                "strip_accent" => settings.strip_accent = value == "true",
                "strip_small" => settings.strip_small = value == "true",
                "every_tray" => settings.every_tray = value.parse().unwrap_or(0),
                "every_min" => settings.every_min = value.parse().unwrap_or(0),
                "tray_panel" => settings.tray_panel = value == "true",
                "monitor_width" => settings.monitor_width = value.parse().unwrap_or(0),
                "monitor_below" => settings.monitor_below = value == "true",
                "monitor_bare" => settings.monitor_bare = value == "true",
                "monitor_order" => value.clone_into(&mut settings.monitor_order),
                "strip_ink" => settings.strip_ink = value.parse().unwrap_or(0),
                "strip_decimals" => settings.strip_decimals = value == "true",
                "strip_off" => value.clone_into(&mut settings.strip_off),
                "strip_max" => settings.strip_max = value.parse().unwrap_or(0),
                "software_drawing" => settings.software_drawing = value == "true",
                "no_motion" => settings.no_motion = value == "true",
                "no_window_motion" => settings.no_window_motion = value == "true",
                "strip_every" => settings.strip_every = value == "true",
                "warn_critical" => settings.warn_critical = value.parse().unwrap_or(0),
                "reopen_page" => settings.reopen_page = value == "true",
                "last_page" => value.clone_into(&mut settings.last_page),
                "nav_top" => settings.nav_top = value == "true",
                "esc_hides" => settings.esc_hides = value == "true",
                "solid" => settings.solid = value == "true",
                "overview_off" => value.clone_into(&mut settings.overview_off),
                "no_glass" => settings.no_glass = value == "true",
                "font" => value.clone_into(&mut settings.font),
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
    fn saved_values_go_on_each_time_the_app_opens() {
        let limits = Limits {
            cpu: 20,
            ..Limits::default()
        };
        let saved = BTreeMap::from([(
            "game.exe".to_owned(),
            Saved {
                limits: limits.clone(),
                at_start: true,
            },
        )]);
        let (mut done, mut on) = (BTreeSet::new(), BTreeMap::new());
        let open = BTreeSet::from(["game.exe"]);
        let shut = BTreeSet::new();
        assert_eq!(due(&saved, &mut done, &shut, &on).len(), 0);
        assert_eq!(due(&saved, &mut done, &open, &on).len(), 1);
        // Still open: values taken off by hand stay off.
        assert_eq!(due(&saved, &mut done, &open, &on).len(), 0);
        due(&saved, &mut done, &shut, &on);
        assert_eq!(due(&saved, &mut done, &open, &on).len(), 1);
        // Values set by hand are not replaced, then or after they come off.
        due(&saved, &mut done, &shut, &on);
        on.insert("game.exe".to_owned(), limits);
        assert_eq!(due(&saved, &mut done, &open, &on).len(), 0);
        on.clear();
        assert_eq!(due(&saved, &mut done, &open, &on).len(), 0);
    }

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
            seen_version: "1.2.0".to_owned(),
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
            iec: true,
            text_size: 110,
            still: true,
            every: 2,
            warn_cpu: 80,
            warn_ram: 95,
            warn_hold: 60,
            hotkey_key: "J".to_owned(),
            guard_end: true,
            pins: "a.exe,b.exe".to_owned(),
            notes: "a.exe:keep this one".to_owned(),
            widths: "CPU=90".to_owned(),
            heat: true,
            language: "id".to_owned(),
            monitor_big: true,
            monitor_locked: true,
            tray_look: "Bar".to_owned(),
            percent: true,
            marks_off: "admin".to_owned(),
            details_mode: "hidden".to_owned(),
            hide_rules: "x.exe".to_owned(),
            only_pinned: true,
            no_ask_end: true,
            file_manager: "C:\\fm.exe".to_owned(),
            ignore_growth: "y.exe".to_owned(),
            map_by: "both".to_owned(),
            hidden_devices: "disk:D:\\".to_owned(),
            device_order: "gpu|cpu".to_owned(),
            device_names: "gpu=Card".to_owned(),
            history_top: 40,
            history_days: 7,
            history_folder: "D:\\h".to_owned(),
            tray_style: "trend".to_owned(),
            tray_hidden: true,
            monitor_opacity: 80,
            monitor_through: true,
            monitor_off: "GPU".to_owned(),
            monitor_strip: true,
            strip_accent: true,
            strip_small: true,
            strip_every: true,
            software_drawing: true,
            no_motion: true,
            no_window_motion: true,
            every_tray: 2,
            every_min: 2,
            tray_panel: true,
            monitor_width: 2,
            monitor_below: true,
            monitor_bare: true,
            monitor_order: "RAM,CPU".to_owned(),
            strip_ink: 2,
            strip_decimals: true,
            strip_off: "RAM,CPU".to_owned(),
            strip_max: 2,
            warn_critical: 98,
            reopen_page: true,
            last_page: "History".to_owned(),
            nav_top: true,
            esc_hides: true,
            overview_off: "chart".to_owned(),
            solid: true,
            no_glass: true,
            font: "Segoe UI".to_owned(),
            since: 20_800,
            star_asked: true,
            cpu_sets: true,
            history_mb: 50,
            lane_order: "1,0".to_owned(),
            lanes_tall: 3,
            device_width: 340,
            engines_together: true,
            cards: "small".to_owned(),
            no_status: true,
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

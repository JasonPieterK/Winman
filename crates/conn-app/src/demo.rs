//! A made-up PC, for trying the screens without changing anything.

use conn_core::{App, Kind, Proc, Reading};

const GB: u64 = 1024 * 1024 * 1024;
const MB: u64 = 1024 * 1024;

/// key, name, kind, processes, CPU %, RAM MB, GPU %, disk MB/s
type Row = (&'static str, &'static str, Kind, u32, f32, u64, f32, u64);

const ROWS: &[Row] = &[
    (
        "fortniteclient-win64-shipping.exe",
        "Fortnite",
        Kind::Game,
        1,
        34.0,
        4900,
        58.0,
        12,
    ),
    (
        "hd-player.exe",
        "BlueStacks",
        Kind::App,
        4,
        14.0,
        3170,
        9.0,
        8,
    ),
    ("chrome.exe", "Chrome", Kind::App, 11, 7.0, 2460, 3.0, 2),
    ("obs64.exe", "OBS Studio", Kind::App, 2, 4.0, 720, 6.0, 24),
    ("discord.exe", "Discord", Kind::App, 6, 1.5, 610, 1.0, 0),
    ("spotify.exe", "Spotify", Kind::App, 5, 0.8, 340, 0.0, 0),
    ("code.exe", "VS Code", Kind::App, 9, 0.6, 910, 0.0, 1),
    ("steam.exe", "Steam", Kind::App, 3, 0.4, 280, 0.0, 0),
    (
        "explorer.exe",
        "Explorer",
        Kind::Windows,
        1,
        0.9,
        190,
        0.0,
        0,
    ),
    ("dwm.exe", "Dwm", Kind::Windows, 1, 1.4, 140, 2.0, 0),
    ("system", "System", Kind::Windows, 1, 2.6, 20, 0.0, 3),
    ("msmpeng.exe", "MsMpEng", Kind::Shield, 1, 0.7, 260, 0.0, 1),
];

pub fn sample(tick: u64) -> (Reading, Vec<App>) {
    let wave = |phase: f32| 1.0 + 0.18 * ((tick as f32 * 0.23 + phase).sin());
    let mut apps = Vec::new();
    let mut pid = 1000;
    for (i, (key, name, kind, count, cpu, ram, gpu, disk)) in ROWS.iter().enumerate() {
        let factor = wave(i as f32 * 1.7);
        let n = *count as f32;
        let procs: Vec<Proc> = (0..*count)
            .map(|k| {
                pid += 4;
                // The first process of an app does most of the work.
                let share = if k == 0 { 0.6 } else { 0.4 / (n - 1.0) };
                let share = if *count == 1 { 1.0 } else { share };
                Proc {
                    pid,
                    cpu: cpu * factor * share,
                    ram: (*ram as f32 * MB as f32 * share) as u64,
                    disk: (*disk as f32 * MB as f32 * share) as u64,
                    gpu: Some(gpu * factor * share),
                }
            })
            .collect();
        apps.push(App {
            key: (*key).to_owned(),
            name: (*name).to_owned(),
            exe: None,
            kind: *kind,
            cpu: cpu * factor,
            ram: ram * MB,
            disk: disk * MB,
            gpu: Some(gpu * factor),
            procs,
        });
    }
    let reading = Reading {
        cpu: apps.iter().map(|a| a.cpu).sum::<f32>().min(100.0),
        ram: apps.iter().map(|a| a.ram).sum::<u64>() + 2 * GB,
        ram_total: 32 * GB,
        disk: apps.iter().map(|a| a.disk).sum(),
        net: (1_400_000.0 * wave(2.0)) as u64,
        gpu: Some(apps.iter().filter_map(|a| a.gpu).sum::<f32>().min(100.0)),
        vram: Some((5.9 * wave(4.0).min(1.1) * GB as f32) as u64),
        vram_total: Some(11 * GB),
    };
    (reading, apps)
}

//! A made-up PC, for trying the screens without changing anything.

use conn_core::power::Plan;
use conn_core::procs::Info;
use conn_core::pulse::Pulse;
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

pub fn net_use() -> std::collections::HashMap<String, conn_core::netuse::Traffic> {
    let traffic = |received: u64, sent: u64| conn_core::netuse::Traffic {
        received,
        sent,
        loopback: 0,
    };
    [
        ("chrome.exe", traffic(820_000, 61_000)),
        ("discord.exe", traffic(48_000, 39_000)),
        (
            "fortniteclient-win64-shipping.exe",
            traffic(310_000, 120_000),
        ),
        ("steam.exe", traffic(2_100_000, 14_000)),
    ]
    .into_iter()
    .map(|(key, t)| (key.to_owned(), t))
    .collect()
}

pub fn pulse(second: f32) -> Pulse {
    let tick = (second + 60.0).max(0.0);
    let (a, _) = sample(tick as u64);
    let (b, _) = sample(tick as u64 + 1);
    let part = tick.fract();
    let mix = |from: f32, to: f32| from + (to - from) * part;
    // A little quick movement on top, as a real PC has.
    let shake = 1.0 + 0.06 * (second * 5.3).sin() * (second * 1.9).cos();
    Pulse {
        cpu: (mix(a.cpu, b.cpu) * shake).clamp(0.0, 100.0),
        ram: a.ram,
        gpu: a
            .gpu
            .map(|g| (mix(g, b.gpu.unwrap_or(g)) * shake).clamp(0.0, 100.0)),
        vram: a.vram,
        disk: (mix(a.disk as f32, b.disk as f32) * shake) as u64,
        net: (mix(a.net as f32, b.net as f32) * shake) as u64,
    }
}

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
        gpu_temperature: Some(66.0),
        cpu_temperature: None,
        power_watts: Some((62.0 * wave(2.0)).round()),
        idle_states: None,
        vram_total: Some(11 * GB),
        npu: None,
        engines: vec![
            ("3D".to_owned(), (71.0 * wave(1.0)).min(100.0)),
            ("Copy".to_owned(), 6.0 * wave(2.0)),
            ("VideoDecode".to_owned(), 14.0 * wave(3.0)),
            ("VideoEncode".to_owned(), 22.0 * wave(4.0)),
        ],
    };
    (reading, apps)
}

use std::net::SocketAddr;

use conn_core::Connection;
use conn_core::connections::State as Link;
use conn_core::detail::{Adapter, Disk, Machine, Memory};
use conn_core::health::Health;
use conn_core::history::{self, Record};
use conn_core::services::{Action, Service, Start, State};
use conn_core::startup::{Item, Place};

pub fn machine(tick: u64) -> Machine {
    let wave = |phase: f32| 1.0 + 0.3 * ((tick as f32 * 0.31 + phase).sin());
    Machine {
        fans: vec![(1, 1180), (2, 940)],
        fan_chip: "NCT6798D".to_owned(),
        lists: Some((GB / 2, 11 * GB, 5 * GB)),
        dimm_temps: vec![(1, 41.0), (3, 42.0)],
        core_temps: (0..6).map(|i| 52.0 + wave(i as f32) * 4.0).collect(),
        power_limits: Some(conn_core::thermal::PowerLimits {
            long: Some(65.0),
            short: Some(130.0),
            design: Some(65.0),
        }),
        timings: vec![(
            0,
            conn_core::board::Timings {
                speed: 3200,
                cl: 16,
                rcd_read: 18,
                rp: 18,
                ras: 36,
                rc: 58,
                rfc: 560,
                refi: 12480,
                faw: 34,
                rrd_short: 4,
                rrd_long: 6,
                wr: 24,
                cwl: 16,
                wtr_short: 4,
                wtr_long: 12,
                rtp: 12,
                command_rate: 1,
                gear_down: true,
                rcd_write: 18,
            },
        )],
        cpu_name: "Sample 6 core processor".to_owned(),
        threads: (0..12)
            .map(|i| (38.0 * wave(i as f32)).min(100.0))
            .collect(),
        cores: 6,
        mhz: 4200,
        uptime: 9 * 3600 + tick,
        ram_used: 15 * GB,
        ram_total: 32 * GB,
        ram_free: 17 * GB,
        swap_used: 2 * GB,
        swap_total: 8 * GB,
        disks: vec![
            Disk {
                name: "Windows".to_owned(),
                mount: "C:\\".to_owned(),
                kind: "SSD",
                total: 930 * GB,
                free: 312 * GB,
                read: (38.0 * MB as f32 * wave(1.0)) as u64,
                write: (9.0 * MB as f32 * wave(3.0)) as u64,
                temperature: Some(41),
                active: Some((14.0 * wave(1.0)).round()),
                response: Some(0.4 * wave(2.0)),
                health: Some(Health {
                    used: Some(4),
                    spare: Some(100),
                    written_bytes: 21_000 * GB,
                    read_bytes: 34_000 * GB,
                    power_on_hours: 6200,
                    power_cycles: 940,
                    unsafe_shutdowns: 12,
                    ..Health::default()
                }),
            },
            Disk {
                name: "Data".to_owned(),
                mount: "D:\\".to_owned(),
                kind: "Hard disk",
                total: 1860 * GB,
                free: 1204 * GB,
                read: (2.0 * MB as f32 * wave(2.0)) as u64,
                write: 0,
                temperature: Some(33),
                active: Some(3.0),
                response: Some(9.8 * wave(1.0)),
                health: None,
            },
        ],
        adapters: vec![Adapter {
            name: "Ethernet".to_owned(),
            mac: "00:00:5e:00:53:01".to_owned(),
            addresses: vec!["192.0.2.14".to_owned()],
            down: (1_200_000.0 * wave(2.0)) as u64,
            up: (210_000.0 * wave(4.0)) as u64,
            received: 8 * GB,
            sent: GB,
        }],
        gpu_temperature: Some((66.0 * (0.9 + 0.1 * wave(1.0))).round()),
        gpu_power: Some((62.0 * wave(2.0)).min(100.0).round()),
        gpu_fan: Some(1650),
        board_temperature: Some(47.0),
        memory: Some(Memory {
            commit_used: 21 * GB,
            commit_limit: 40 * GB,
            commit_peak: 26 * GB,
            cached: 9 * GB,
            paged_pool: 640 * MB,
            nonpaged_pool: 380 * MB,
            handles: 98_000,
            threads: 2900,
        }),
        battery: None,
        kernel: Some((6.0 * wave(2.0)).round()),
        skipped: Vec::new(),
        power_watts: Some((62.0 * wave(2.0)).round()),
        idle_states: Some([12.0, 4.0, (48.0 * wave(1.0)).round()]),
        efficient: Vec::new(),
    }
}

/// A few made-up events.
pub fn notes(now: u64) -> Vec<history::Note> {
    [
        (5 * 3600, "PC started"),
        (5 * 3600 - 60, "Conn opened"),
        (2400, "Limits set for BlueStacks"),
        (600, "ALL OFF pressed"),
    ]
    .into_iter()
    .map(|(ago, words)| history::Note {
        time: now.saturating_sub(ago),
        words: words.to_owned(),
    })
    .collect()
}

/// Thirty days of made-up records, merged the way real ones are.
pub fn history(now: u64) -> Vec<Record> {
    let count = history::KEEP / history::MERGED;
    let fine = history::FINE / history::EVERY;
    let old = (0..count)
        .map(|i| now - (count - i) * history::MERGED)
        .filter(|time| *time + history::FINE < now);
    let new = (0..fine).map(|i| now - (fine - i) * history::EVERY);
    let moved = net_use();
    old.chain(new)
        .map(|time| {
            let (reading, apps) = sample(time / 15);
            // A swell over the day, so longer ranges have a shape.
            let swell = 0.6 + 0.4 * (time as f32 * std::f32::consts::TAU / 86_400.0).sin();
            let mut top: Vec<(String, f32)> = apps
                .iter()
                .map(|a| (a.name.clone(), a.cpu * swell))
                .collect();
            top.sort_by(|a, b| b.1.total_cmp(&a.1));
            top.truncate(history::TOP);
            let part = |of: &dyn Fn(&App) -> f32| {
                let mut found: Vec<(String, f32)> = apps
                    .iter()
                    .map(|a| (a.name.clone(), of(a) * swell))
                    .filter(|p| p.1 > 0.0)
                    .collect();
                found.sort_by(|a, b| b.1.total_cmp(&a.1));
                found.truncate(history::PARTS);
                found
            };
            let by_app = [
                part(&|a| a.gpu.unwrap_or(0.0)),
                part(&|a| a.ram as f32),
                part(&|a| a.ram as f32 / 8.0),
                part(&|a| a.disk as f32),
                part(&|a| {
                    moved
                        .get(&a.key)
                        .map_or(0.0, |t| (t.sent + t.received) as f32)
                }),
            ];
            Record {
                by_app,
                time,
                cpu: reading.cpu * swell,
                gpu: reading.gpu.unwrap_or(0.0) * swell,
                ram: (reading.ram as f32 * swell) as u64,
                vram: reading.vram.unwrap_or(0),
                disk: (reading.disk as f32 * swell) as u64,
                net: (reading.net as f32 * swell) as u64,
                top,
                watts: reading.power_watts.map(|w| w * swell),
                peaks: Some((
                    (reading.cpu * swell * 1.3).min(100.0),
                    (reading.gpu.unwrap_or(0.0) * swell * 1.2).min(100.0),
                )),
            }
        })
        .collect()
}

pub fn services() -> Vec<Service> {
    let row = |name: &str, display: &str, state, start, pid| Service {
        name: name.to_owned(),
        display: display.to_owned(),
        state,
        start,
        pid,
        path: match name {
            "BstHdAndroidSvc" => r"C:\Program Files\BlueStacks_nxt\HD-Player.exe",
            "NvContainerLocalSystem" => r"C:\Program Files\NVIDIA Corporation\nvcontainer.exe",
            _ => r"C:\Windows\System32\svchost.exe -k netsvcs",
        }
        .to_owned(),
        locked: conn_core::services::locked(name),
    };
    use Start::{Automatic, Disabled, Manual};
    use State::{Running, Stopped};
    vec![
        row("Audiosrv", "Windows Audio", Running, Automatic, 2210),
        row(
            "BITS",
            "Background Intelligent Transfer Service",
            Stopped,
            Manual,
            0,
        ),
        row(
            "BstHdAndroidSvc",
            "BlueStacks Android Service",
            Running,
            Manual,
            4120,
        ),
        row("EasyAntiCheat", "EasyAntiCheat", Stopped, Manual, 0),
        row("Fax", "Fax", Stopped, Disabled, 0),
        row(
            "NvContainerLocalSystem",
            "NVIDIA LocalSystem Container",
            Running,
            Automatic,
            1888,
        ),
        row(
            "RpcSs",
            "Remote Procedure Call (RPC)",
            Running,
            Automatic,
            980,
        ),
        row("Spooler", "Print Spooler", Running, Automatic, 3012),
        row("SysMain", "SysMain", Running, Automatic, 3340),
        row(
            "WinDefend",
            "Microsoft Defender Antivirus Service",
            Running,
            Automatic,
            4412,
        ),
        row("WSearch", "Windows Search", Running, Automatic, 5120),
        row(
            "XblAuthManager",
            "Xbox Live Auth Manager",
            Stopped,
            Manual,
            0,
        ),
    ]
}

pub fn act(list: &mut Vec<Service>, name: &str, action: Action) {
    if action == Action::Delete {
        list.retain(|s| s.name != name || s.locked);
    }
    for s in list.iter_mut().filter(|s| s.name == name && !s.locked) {
        match action {
            Action::Start | Action::Restart => {
                s.state = State::Running;
                s.pid = 6000;
            }
            Action::Stop => {
                s.state = State::Stopped;
                s.pid = 0;
            }
            Action::SetStart(kind) => s.start = kind,
            Action::Delete => {}
        }
    }
}

pub fn startup() -> Vec<Item> {
    let item = |name: &str, title: &str, command: &str, place, enabled, broken, locked| Item {
        name: name.to_owned(),
        title: title.to_owned(),
        command: command.to_owned(),
        place,
        enabled,
        broken,
        locked,
    };
    let run = |name: &str, command: &str, enabled| {
        item(name, name, command, Place::UserRun, enabled, false, false)
    };
    vec![
        run(
            "Discord",
            r"C:\Users\you\AppData\Local\Discord\Update.exe --processStart Discord.exe",
            true,
        ),
        run(
            "EpicGamesLauncher",
            r"C:\Program Files (x86)\Epic Games\Launcher\Portal\EpicGamesLauncher.exe -silent",
            false,
        ),
        item(
            r"\GoogleUpdateTaskMachine",
            "GoogleUpdateTaskMachine",
            r"C:\Program Files (x86)\Google\Update\GoogleUpdate.exe",
            Place::Task,
            true,
            false,
            false,
        ),
        item(
            "OldTool",
            "OldTool",
            r"C:\Tools\Old\tool.exe --tray",
            Place::UserRun,
            true,
            true,
            false,
        ),
        item(
            r"SpotifyAB.SpotifyMusic_zpdnekdrzrea0\Spotify",
            "SpotifyMusic",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0",
            Place::Store,
            true,
            false,
            false,
        ),
        run(
            "Steam",
            r"C:\Program Files (x86)\Steam\steam.exe -silent",
            true,
        ),
        item(
            "SecurityHealth",
            "SecurityHealth",
            r"%windir%\system32\SecurityHealthSystray.exe",
            Place::MachineRun,
            true,
            false,
            false,
        ),
        item(
            r"\Microsoft\Windows\TextServicesFramework\MsCtfMonitor",
            "MsCtfMonitor",
            "",
            Place::Task,
            true,
            false,
            true,
        ),
    ]
}

/// Made-up facts about the sample processes.
pub fn details(apps: &[App]) -> std::collections::HashMap<u32, Info> {
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut found = std::collections::HashMap::new();
    for (i, app) in apps.iter().enumerate() {
        let first = app.procs.first().map_or(0, |p| p.pid);
        let windowed = !matches!(
            app.key.as_str(),
            "steam.exe" | "spotify.exe" | "dwm.exe" | "msmpeng.exe" | "system"
        );
        for (k, p) in app.procs.iter().enumerate() {
            let system = app.kind != Kind::App && app.kind != Kind::Game;
            let path = if system {
                format!(r"C:\Windows\System32\{}", app.key)
            } else {
                format!(r"C:\Program Files\{}\{}", app.name, app.key)
            };
            found.insert(
                p.pid,
                Info {
                    pid: p.pid,
                    parent: if k == 0 { 0 } else { first },
                    started: started - 600 * (i as u64 + 1) + k as u64,
                    command: format!("\"{path}\""),
                    path,
                    user: if system { "SYSTEM" } else { "you" }.to_owned(),
                    session: u32::from(!system),
                    priority: "Normal",
                    threads: 8 + (p.pid % 40),
                    handles: 200 + (p.pid % 900),
                    private: p.ram * 4 / 5,
                    cpu_time: u64::from(p.pid) * 97,
                    elevated: Some(system),
                    arch: "x64",
                    title: if k == 0 && windowed {
                        app.name.clone()
                    } else {
                        String::new()
                    },
                    description: app.name.clone(),
                    company: "Sample company".to_owned(),
                    version: "1.0.0".to_owned(),
                    kernel_time: u64::from(p.pid) * 21,
                    peak: p.ram * 6 / 5,
                    page_faults: p.pid * 310,
                    read: u64::from(p.pid) * 1_700_000,
                    written: u64::from(p.pid) * 400_000,
                    hung: false,
                    counters: conn_core::procs::Counters {
                        user_time: u64::from(p.pid) * 70,
                        switches: u64::from(p.pid) * 911,
                        virtual_size: p.ram * 6,
                        commit: p.ram * 9 / 10,
                        shared: p.ram / 5,
                        paged_pool: 180 << 10,
                        nonpaged_pool: 22 << 10,
                        hard_faults: p.pid % 70,
                        read_ops: u64::from(p.pid) * 31,
                        write_ops: u64::from(p.pid) * 12,
                        other_ops: u64::from(p.pid) * 55,
                        other_bytes: u64::from(p.pid) * 9_000,
                        peak_threads: 12 + (p.pid % 60),
                        suspended: false,
                    },
                    switch_rate: u64::from(p.pid % 500),
                    cores: 12,
                    io_priority: "Normal",
                    signed: if system || i % 4 != 0 {
                        "Signed"
                    } else {
                        "Unsigned"
                    },
                    windows: if k == 0 && windowed {
                        vec![app.name.clone()]
                    } else {
                        Vec::new()
                    },
                    ..Info::default()
                },
            );
        }
    }
    found
}

pub fn handles() -> Vec<String> {
    [
        "41 in all: 6 File, 14 Key, 12 Event, 9 Mutant",
        r"File: C:\Users\you\AppData\Local\Game\settings.ini",
        r"Key: HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion",
    ]
    .map(str::to_owned)
    .to_vec()
}

pub fn modules() -> Vec<String> {
    ["ntdll.dll", "kernel32.dll", "user32.dll", "d3d11.dll"]
        .map(|name| format!(r"C:\Windows\System32\{name}"))
        .to_vec()
}

/// Made-up power plans.
pub fn plans() -> Vec<Plan> {
    [(1, "Balanced"), (2, "High performance"), (3, "Power saver")]
        .map(|(id, name)| Plan {
            id,
            name: name.to_owned(),
        })
        .to_vec()
}

pub fn connections() -> Vec<Connection> {
    let at = |s: &str| s.parse::<SocketAddr>().ok();
    let (_, apps) = sample(0);
    let pid = |key: &str| {
        apps.iter()
            .find(|a| a.key == key)
            .and_then(|a| a.procs.first())
            .map_or(4, |p| p.pid)
    };
    // Addresses from the ranges kept for documentation.
    let rows = [
        (
            "chrome.exe",
            "192.0.2.14:50211",
            "198.51.100.7:443",
            Link::Connected,
        ),
        (
            "chrome.exe",
            "192.0.2.14:50212",
            "203.0.113.20:443",
            Link::Connected,
        ),
        (
            "discord.exe",
            "192.0.2.14:50302",
            "198.51.100.44:443",
            Link::Connected,
        ),
        (
            "fortniteclient-win64-shipping.exe",
            "192.0.2.14:50555",
            "203.0.113.9:9000",
            Link::Connected,
        ),
        (
            "steam.exe",
            "192.0.2.14:50610",
            "198.51.100.90:27017",
            Link::Closing,
        ),
        (
            "spotify.exe",
            "192.0.2.14:50702",
            "203.0.113.61:4070",
            Link::Connected,
        ),
        ("system", "0.0.0.0:445", "", Link::Listening),
        ("hd-player.exe", "127.0.0.1:5555", "", Link::Listening),
    ];
    let mut list: Vec<Connection> = rows
        .iter()
        .filter_map(|(key, local, remote, state)| {
            Some(Connection {
                tcp: true,
                local: at(local)?,
                remote: at(remote),
                state: *state,
                pid: pid(key),
            })
        })
        .collect();
    if let Some(local) = at("0.0.0.0:5353") {
        list.push(Connection {
            tcp: false,
            local,
            remote: None,
            state: Link::None,
            pid: pid("chrome.exe"),
        });
    }
    list
}

pub fn facts() -> conn_core::detail::Facts {
    let slot = |name: &str, gigabytes: u64| conn_core::smbios::Slot {
        name: name.to_owned(),
        size: gigabytes << 30,
        speed: if gigabytes > 0 { 3200 } else { 0 },
        maker: if gigabytes > 0 { "Kingston" } else { "" }.to_owned(),
        part: String::new(),
        kind: 26,
    };
    conn_core::detail::Facts {
        board: ("Sample B650M board".to_owned(), "2.10".to_owned()),
        cpu: vec![
            ("L1 cache", "480 KB".to_owned()),
            ("L2 cache", "7 MB".to_owned()),
            ("L3 cache", "25 MB".to_owned()),
            ("Virtualization", "On".to_owned()),
        ],
        slots: vec![
            slot("DIMM_A1", 0),
            slot("DIMM_A2", 16),
            slot("DIMM_B1", 0),
            slot("DIMM_B2", 16),
        ],
        page_files: vec![("C:\\pagefile.sys".to_owned(), 600 << 20, 4 << 30)],
        links: vec![("Ethernet".to_owned(), 1_000_000_000)],
        drives: vec![("C:\\".to_owned(), "Samsung SSD 970".to_owned(), "NVMe")],
        gpu: vec![
            ("Core clock", "1582 MHz".to_owned()),
            ("Memory clock", "5505 MHz".to_owned()),
            ("PCI Express", "Gen 3 x16".to_owned()),
        ],
    }
}

/// What the graphics status looks like, with made-up answers.
pub fn gpu_status(
    wanted: &std::collections::BTreeMap<String, conn_core::Limits>,
) -> std::collections::BTreeMap<String, Vec<(bool, String)>> {
    use conn_core::limits::{GPU_NORMAL, GPU_PRIORITIES};

    let mut status = std::collections::BTreeMap::new();
    for (key, limits) in wanted {
        let mut lines = Vec::new();
        if limits.gpu != GPU_NORMAL {
            let level = GPU_PRIORITIES[limits.gpu];
            lines.push((
                true,
                format!("GPU priority {level}: Windows confirms it (sample)."),
            ));
        }
        if let Some(fps) = limits.fps {
            lines.push((
                false,
                format!("Frame cap {fps} is saved. Restart the app to apply it (sample)."),
            ));
        }
        if !lines.is_empty() {
            status.insert(key.clone(), lines);
        }
    }
    status
}

/// Sample lines in the shape of a self test report.
pub fn self_test() -> Vec<String> {
    [
        "Sample data: nothing was tested.",
        "PASS       CPU limit: 96% used, 25% at 25%, 97% after ALL OFF.",
        "CAN'T TEST GPU power limit: run Conn as administrator to include it",
    ]
    .map(str::to_owned)
    .into()
}

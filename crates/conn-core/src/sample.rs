//! One reading of the PC, with programs grouped into apps.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::Instant;

use sysinfo::{Networks, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::classify::{self, Kind};

#[derive(Debug, Clone, Default)]
pub struct Proc {
    pub pid: u32,
    /// Percent of the whole PC.
    pub cpu: f32,
    pub ram: u64,
    /// Bytes per second.
    pub disk: u64,
    pub gpu: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct App {
    /// The lower case file name, which is how Conn remembers an app.
    pub key: String,
    pub name: String,
    pub exe: Option<PathBuf>,
    pub kind: Kind,
    pub procs: Vec<Proc>,
    pub cpu: f32,
    pub ram: u64,
    pub disk: u64,
    pub gpu: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct Reading {
    /// Percent of the whole PC.
    pub cpu: f32,
    pub ram: u64,
    pub ram_total: u64,
    /// Bytes per second.
    pub disk: u64,
    /// Bytes per second, both ways.
    pub net: u64,
    /// `None` when Windows or the driver does not report it.
    pub gpu: Option<f32>,
    /// The processor package's power, where the PC has a meter.
    pub power_watts: Option<f32>,
    /// Percent of the time in the idle states C1, C2 and C3.
    pub idle_states: Option<[f32; 3]>,
    /// Each kind of graphics engine and how busy, percent.
    pub engines: Vec<(String, f32)>,
    pub vram: Option<u64>,
    pub vram_total: Option<u64>,
    /// The neural processor's busiest engine, percent, where there is one.
    pub npu: Option<f32>,
    /// Celsius.
    pub gpu_temperature: Option<f32>,
    /// Celsius. Only with the PawnIO driver, and only when switched on.
    pub cpu_temperature: Option<f32>,
}

impl Sampler {
    /// The graphics memory an app's processes held at the last reading.
    pub fn vram_of(&self, app: &App) -> u64 {
        #[cfg(windows)]
        let by_pid = app
            .procs
            .iter()
            .filter_map(|p| self.vram_by_pid.get(&p.pid));
        #[cfg(not(windows))]
        let by_pid = {
            let _ = app;
            std::iter::empty::<&u64>()
        };
        by_pid.sum()
    }
}

/// Seconds since the PC started.
pub fn uptime() -> u64 {
    System::uptime().unwrap_or(0)
}

/// The processor's name, as it gives it.
pub fn processor_name() -> String {
    let Ok(mut system) = System::new() else {
        return String::new();
    };
    system.refresh_cpu_all();
    system
        .cpus()
        .first()
        .map_or_else(String::new, |c| c.brand().trim().to_owned())
}

/// The name and version of Windows, as it gives them.
pub fn system_name() -> String {
    System::long_os_version().unwrap_or_default()
}

pub struct Sampler {
    system: System,
    networks: Option<Networks>,
    last: Instant,
    /// Seconds the last sample covered.
    seconds: f64,
    extra: crate::detail::Extra,
    #[cfg(windows)]
    reader: crate::win::procinfo::Reader,
    #[cfg(windows)]
    gpu: Option<crate::win::gpu::GpuCounters>,
    #[cfg(windows)]
    sensors: Sensors,
    /// Each program's use of the neural processor, from the last reading.
    #[cfg(windows)]
    npu_by_pid: HashMap<u32, f32>,
    engine_by_pid: HashMap<u32, String>,
    npu_engine_by_pid: HashMap<u32, String>,
    #[cfg(windows)]
    vram_by_pid: HashMap<u32, u64>,
    /// The last power and idle readings, for the Performance page.
    #[cfg(windows)]
    states: (Option<f32>, Option<[f32; 3]>),
}

/// Whether another process by this id is running now.
#[cfg(windows)]
fn running(pid: u32) -> bool {
    let id = sysinfo::Pid::from_u32(pid);
    let Ok(mut system) = System::new() else {
        return false;
    };
    system.refresh_processes(ProcessesToUpdate::Some(&[id]), false);
    pid != std::process::id() && system.process(id).is_some()
}

/// The readings behind the Performance page's temperatures.
#[cfg(windows)]
#[derive(Default)]
struct Sensors {
    card: crate::win::sensors::Card,
    /// Whether the graphics card has powered down, and when that was read.
    card_asleep: bool,
    card_looked: Option<Instant>,
    board: Option<crate::win::sensors::Board>,
    /// Disks are asked seldom, so that a sleeping one is not kept awake.
    disks: HashMap<String, Option<i16>>,
    disks_read: Option<Instant>,
    health: HashMap<String, Option<crate::health::Health>>,
    activity: Option<crate::win::machine::Activity>,
    kernel: crate::win::machine::Kernel,
    power: Option<crate::win::machine::Power>,
    probes: Option<crate::probes::Probes>,
    efficient: Vec<bool>,
    cpu: Option<crate::win::pawn::Cpu>,
    fans: Option<crate::win::board::Fans>,
    timings: Vec<(u32, crate::board::Timings)>,
    dimms: Option<crate::win::board::Dimms>,
    lists: Option<crate::win::machine::Lists>,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            system: System::new().expect("this system can list its programs"),
            networks: Networks::new_with_refreshed_list().ok(),
            last: Instant::now(),
            seconds: 1.0,
            extra: crate::detail::Extra::new(),
            #[cfg(windows)]
            reader: Default::default(),
            #[cfg(windows)]
            gpu: crate::win::gpu::GpuCounters::open(),
            #[cfg(windows)]
            npu_by_pid: HashMap::new(),
            engine_by_pid: HashMap::new(),
            npu_engine_by_pid: HashMap::new(),
            #[cfg(windows)]
            vram_by_pid: HashMap::new(),
            #[cfg(windows)]
            states: (None, None),
            #[cfg(windows)]
            sensors: Sensors {
                board: crate::win::sensors::Board::open(),
                activity: crate::win::machine::Activity::open(),
                efficient: crate::win::machine::efficiency_cores(),
                power: crate::win::machine::Power::open(),
                lists: crate::win::machine::Lists::open(),
                probes: Some(crate::probes::Probes::open(
                    crate::journal::data_dir(),
                    running,
                )),
                ..Sensors::default()
            },
        }
    }

    /// Ask the hardware again what was skipped after a crash.
    pub fn retry_probes(&mut self) {
        #[cfg(windows)]
        if let Some(probes) = &mut self.sensors.probes {
            probes.retry();
            self.sensors.disks_read = None;
        }
    }

    pub fn logical_cores(&self) -> usize {
        std::thread::available_parallelism().map_or(1, |n| n.get())
    }

    pub fn gpu_name(&self) -> Option<String> {
        #[cfg(windows)]
        {
            self.gpu.as_ref().and_then(|g| g.name.clone())
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    pub fn npu_name(&self) -> Option<String> {
        #[cfg(windows)]
        {
            let gpu = self.gpu.as_ref()?;
            gpu.npu.as_ref().map(|(name, _)| name.clone())
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    /// Start or stop reading the processor's own temperature sensor.
    pub fn cpu_sensor(&mut self, on: bool) -> crate::thermal::Sensor {
        use crate::thermal::Sensor;
        #[cfg(windows)]
        {
            self.sensors.cpu = None;
            self.sensors.fans = None;
            self.sensors.timings = Vec::new();
            self.sensors.dimms = None;
            if !on {
                return Sensor::Off;
            }
            self.system.refresh_cpu_all();
            let vendor = self.system.cpus().first().map_or("", |c| c.vendor_id());
            let folders: Vec<PathBuf> = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(PathBuf::from))
                .into_iter()
                .chain([crate::journal::data_dir()])
                .collect();
            // The board's own chips, where Conn knows them.
            self.sensors.fans = self
                .sensors
                .probes
                .as_ref()
                .and_then(|p| p.run("board fan chip", || crate::win::board::Fans::open(&folders)))
                .and_then(Result::ok);
            let installed = crate::win::facts::slots()
                .iter()
                .find(|s| s.size > 0 && s.speed > 0)
                .map(|s| (s.kind, s.speed));
            if let Some((kind, speed)) = installed {
                let probes = self.sensors.probes.as_ref();
                self.sensors.timings = probes
                    .and_then(|p| {
                        p.run("memory controller", || {
                            crate::win::board::timings(&folders, vendor, kind, speed)
                        })
                    })
                    .and_then(Result::ok)
                    .unwrap_or_default();
                self.sensors.dimms = probes
                    .and_then(|p| {
                        p.run("memory temperature sensors", || {
                            crate::win::board::Dimms::open(&folders, vendor, kind)
                        })
                    })
                    .and_then(Result::ok);
            }
            match crate::win::pawn::Cpu::open(vendor, &folders) {
                Ok(cpu) => {
                    self.sensors.cpu = Some(cpu);
                    Sensor::Reading
                }
                Err(why) => why,
            }
        }
        #[cfg(not(windows))]
        {
            let _ = on;
            Sensor::Unsupported
        }
    }

    /// The Performance page's readings. Call it right after [`Self::sample`].
    pub fn machine(&mut self) -> crate::detail::Machine {
        #[allow(unused_mut)]
        let mut machine = self
            .extra
            .read(&mut self.system, self.networks.as_ref(), self.seconds);
        #[cfg(windows)]
        {
            let sensors = &mut self.sensors;
            machine.gpu_temperature = sensors.card.temperature;
            machine.gpu_power = sensors.card.power;
            machine.gpu_fan = sensors.card.fan_rpm;
            machine.board_temperature = sensors.board.as_mut().and_then(|b| b.read());
            if sensors
                .disks_read
                .is_none_or(|at| at.elapsed().as_secs() >= 30)
            {
                sensors.disks_read = Some(Instant::now());
                sensors.disks = machine
                    .disks
                    .iter()
                    .map(|d| (d.mount.clone(), crate::win::sensors::disk(&d.mount)))
                    .collect();
                sensors.health = machine
                    .disks
                    .iter()
                    .map(|d| {
                        let ask = || crate::win::machine::drive_health(&d.mount);
                        let health = match &sensors.probes {
                            Some(p) => p.run(&format!("health of disk {}", d.mount), ask).flatten(),
                            None => ask(),
                        };
                        (d.mount.clone(), health)
                    })
                    .collect();
            }
            let activity = sensors.activity.as_mut().map(|a| a.read());
            for disk in &mut machine.disks {
                disk.temperature = sensors.disks.get(&disk.mount).copied().flatten();
                disk.health = sensors.health.get(&disk.mount).copied().flatten();
                let found = disk
                    .mount
                    .chars()
                    .next()
                    .and_then(|letter| activity.as_ref()?.get(&letter.to_ascii_uppercase()));
                disk.active = found.map(|f| f.0);
                disk.response = found.map(|f| f.1);
            }
            machine.memory = crate::win::machine::memory();
            machine.lists = sensors.lists.as_mut().and_then(|l| l.read());
            machine.battery = crate::win::machine::battery();
            machine.kernel = sensors.kernel.read();
            (machine.power_watts, machine.idle_states) = self.states;
            machine.efficient.clone_from(&sensors.efficient);
            if let Some(fans) = &sensors.fans {
                machine.fans = fans.read();
                machine.fan_chip = fans.chip();
            }
            machine.timings.clone_from(&sensors.timings);
            if let Some(dimms) = &sensors.dimms {
                machine.dimm_temps = dimms.read();
            }
            if let Some(cpu) = &mut sensors.cpu {
                machine.core_temps = cpu.parts(&crate::win::machine::core_threads());
                machine.power_limits = cpu.limits();
            }
            machine.skipped = sensors
                .probes
                .as_ref()
                .map(|p| p.skipped())
                .unwrap_or_default();
        }
        machine
    }

    /// The Processes page's facts for the programs of the last sample. A
    /// program with anti-cheat is not opened.
    #[cfg(windows)]
    pub fn details(&mut self, apps: &[App]) -> HashMap<u32, crate::procs::Info> {
        use crate::win::procinfo::Known;

        let open: Vec<sysinfo::Pid> = apps
            .iter()
            .filter(|a| a.kind != Kind::Game)
            .flat_map(|a| &a.procs)
            .map(|p| sysinfo::Pid::from_u32(p.pid))
            .collect();
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&open),
            false,
            ProcessRefreshKind::nothing().with_cmd(UpdateKind::OnlyIfNotSet),
        );
        let known = apps
            .iter()
            .flat_map(|app| app.procs.iter().map(move |p| (app.kind, p.pid)))
            .filter_map(|(kind, pid)| {
                let process = self.system.process(sysinfo::Pid::from_u32(pid))?;
                Some(Known {
                    pid,
                    look: kind != Kind::Game,
                    started: process.start_time(),
                    path: process
                        .exe()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    command: process
                        .cmd()
                        .iter()
                        .map(|part| part.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join(" "),
                    cpu_time: process.accumulated_cpu_time(),
                })
            })
            .collect();
        let mut found = self.reader.read(known);
        if self.gpu.is_some() {
            for (pid, info) in &mut found {
                info.gpu_memory = Some(self.vram_by_pid.get(pid).copied().unwrap_or(0));
            }
        }
        if self.gpu.as_ref().is_some_and(|g| g.npu.is_some()) {
            for (pid, info) in &mut found {
                info.npu = Some(self.npu_by_pid.get(pid).copied().unwrap_or(0.0));
            }
        }
        for (pid, info) in &mut found {
            if let Some(process) = self.system.process(sysinfo::Pid::from_u32(*pid)) {
                // What the last reading counted, over the time it covered.
                let io = process.disk_usage();
                info.read_rate = (io.read_bytes as f64 / self.seconds) as u64;
                info.write_rate = (io.written_bytes as f64 / self.seconds) as u64;
            }
            info.gpu_engine = self.engine_by_pid.get(pid).cloned().unwrap_or_default();
            info.npu_engine = self.npu_engine_by_pid.get(pid).cloned().unwrap_or_default();
        }
        found
    }

    /// Which processes are helpers of another app.
    fn owners(&self) -> HashMap<u32, u32> {
        let facts: Vec<(u32, u32, u64, String, String, bool)> = self
            .system
            .processes()
            .iter()
            .filter(|(_, p)| p.thread_kind().is_none())
            .map(|(pid, p)| {
                let name = p.name().to_string_lossy().to_ascii_lowercase();
                let exe = p.exe();
                let folder = exe
                    .and_then(|e| e.parent())
                    .map(|f| f.display().to_string().to_ascii_lowercase())
                    .unwrap_or_default();
                let ordinary = classify::kind(&name, exe) == Kind::App;
                let parent = p.parent().map_or(0, |p| p.as_u32());
                (pid.as_u32(), parent, p.start_time(), name, folder, ordinary)
            })
            .collect();
        let members: Vec<crate::plan::Member> = facts
            .iter()
            .map(
                |(pid, parent, started, name, folder, ordinary)| crate::plan::Member {
                    pid: *pid,
                    parent: *parent,
                    started: *started,
                    name,
                    folder,
                    ordinary: *ordinary,
                },
            )
            .collect();
        crate::plan::owners(&members)
    }

    pub fn sample(&mut self) -> (Reading, Vec<App>) {
        let seconds = self.last.elapsed().as_secs_f64().max(0.001);
        self.last = Instant::now();
        self.seconds = seconds;

        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .with_disk_usage()
                .with_exe(UpdateKind::OnlyIfNotSet),
        );
        if let Some(networks) = &mut self.networks {
            networks.refresh(true);
        }

        let per_second = |bytes: u64| (bytes as f64 / seconds) as u64;
        let net: u64 = self
            .networks
            .iter()
            .flat_map(|n| n.values())
            .map(|n| n.received() + n.transmitted())
            .sum();

        #[allow(unused_mut)]
        let mut reading = Reading {
            cpu: self.system.global_cpu_usage(),
            ram: self.system.used_memory(),
            ram_total: self.system.total_memory(),
            net: per_second(net),
            ..Reading::default()
        };

        #[allow(unused_mut)]
        let mut gpu_by_pid: HashMap<u32, f32> = HashMap::new();
        #[cfg(windows)]
        if let Some(counters) = &mut self.gpu
            && let Some(sample) = counters.sample()
        {
            reading.gpu = Some(sample.total);
            reading.engines = sample.engines;
            reading.vram = sample.vram;
            reading.vram_total = counters.vram_total;
            gpu_by_pid = sample.by_pid;
            self.vram_by_pid = sample.vram_by_pid;
            self.engine_by_pid = sample.engine_by_pid;
            self.npu_engine_by_pid = sample.npu_engine_by_pid;
            (reading.npu, self.npu_by_pid) = match sample.npu {
                Some((total, by_pid)) => (Some(total), by_pid),
                None => (None, HashMap::new()),
            };
            // A card that has powered down is left asleep.
            if self
                .sensors
                .card_looked
                .is_none_or(|t| t.elapsed().as_secs() >= 2)
            {
                self.sensors.card_asleep = crate::win::sensors::card_asleep();
                self.sensors.card_looked = Some(Instant::now());
            }
            self.sensors.card = counters
                .adapter
                .filter(|_| !self.sensors.card_asleep)
                .map(crate::win::sensors::card)
                .unwrap_or_default();
            reading.gpu_temperature = self.sensors.card.temperature;
        }
        #[cfg(windows)]
        {
            reading.cpu_temperature = self.sensors.cpu.as_mut().and_then(|c| c.read());
            (reading.power_watts, reading.idle_states) = self
                .sensors
                .power
                .as_mut()
                .map_or((None, None), |p| p.read());
            self.states = (reading.power_watts, reading.idle_states);
        }

        let cores = self.logical_cores() as f32;
        let owners = self.owners();
        let mut apps: BTreeMap<String, App> = BTreeMap::new();
        for (pid, process) in self.system.processes() {
            // Linux lists threads as processes; Windows does not.
            if process.thread_kind().is_some() {
                continue;
            }
            let file = process.name().to_string_lossy().into_owned();
            let pid = pid.as_u32();
            if pid == 0 {
                continue;
            }
            let io = process.disk_usage();
            let proc = Proc {
                pid,
                cpu: process.cpu_usage() / cores,
                ram: process.memory(),
                disk: per_second(io.read_bytes + io.written_bytes),
                gpu: reading
                    .gpu
                    .map(|_| gpu_by_pid.get(&pid).copied().unwrap_or(0.0)),
            };
            reading.disk += proc.disk;
            // A helper is counted with the app that started it.
            let owner = owners
                .get(&pid)
                .and_then(|o| self.system.process(sysinfo::Pid::from_u32(*o)));
            let (file, process) = match owner {
                Some(owner) => (owner.name().to_string_lossy().into_owned(), owner),
                None => (file, process),
            };
            let exe = process.exe().map(PathBuf::from);
            let key = file.to_ascii_lowercase();
            let app = apps.entry(key.clone()).or_insert_with(|| App {
                name: classify::display_name(&file),
                kind: classify::kind(&file, exe.as_deref()),
                key,
                exe,
                procs: Vec::new(),
                cpu: 0.0,
                ram: 0,
                disk: 0,
                gpu: reading.gpu.map(|_| 0.0),
            });
            app.cpu += proc.cpu;
            app.ram += proc.ram;
            app.disk += proc.disk;
            if let (Some(total), Some(g)) = (app.gpu.as_mut(), proc.gpu) {
                *total += g;
            }
            app.procs.push(proc);
        }
        (reading, apps.into_values().collect())
    }
}

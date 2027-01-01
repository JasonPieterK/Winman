//! The background thread: reads the PC, applies limits and feeds the guard.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use conn_core::history::{self, Record};
use conn_core::netuse::Traffic;
use conn_core::power::{CardClock, CardPower, Plan};
use conn_core::procs::{Info, WindowAction};
use conn_core::pulse::{Pulse, Pulser};
use conn_core::services::{Action, Service};
use conn_core::startup::{Item, Place};
use conn_core::thermal::Sensor;
use conn_core::update::Release;
use conn_core::{App, Connection, Limits, Machine, Reading};
use futures::channel::mpsc::UnboundedSender;
use gpui::RenderImage;

use crate::updater;

pub enum Command {
    Want {
        wanted: BTreeMap<String, Limits>,
        chosen: Vec<String>,
    },
    AllOff,
    /// How much history to keep, and where.
    History {
        top: u32,
        days: u32,
        /// The most the file may take, in MB. 0 is no limit.
        mb: u32,
        folder: String,
    },
    /// Ask the hardware again what was skipped after a crash.
    RetryProbes,
    Heartbeat,
    /// Whether the hang guard lets go by itself.
    Guard(bool),
    /// Whether it may also end the programs it was limiting.
    GuardEnds(bool),
    /// Choose cores with CPU Sets instead of affinity.
    CpuSets(bool),
    /// Seconds between full readings.
    Rate(u32),
    End(Vec<u32>),
    /// Which extra readings the visible page needs.
    Watch(Watch),
    Service {
        name: String,
        action: Action,
    },
    Startup {
        place: Place,
        name: String,
        on: bool,
    },
    DeleteStartup {
        place: Place,
        name: String,
    },
    PowerPlan(u128),
    /// Lower the graphics power limit, or put it back.
    GpuPower(Option<u32>),
    /// Slow the graphics card's clock by so many MHz, or put it back.
    GpuClock(Option<u32>),
    /// Games with anti-cheat that you chose to change anyway.
    Allow(BTreeSet<String>),
    /// Cap the processor's speed as a percentage; `None` puts it back.
    CpuCeiling(Option<u32>),
    /// Read the hardware facts that seldom change.
    ReadFacts,
    /// Delete every record of the past.
    ClearHistory,
    /// Run the self test and write its report here.
    SelfTest(std::path::PathBuf),
    /// Which card a program draws with: 0 lets Windows decide.
    GpuChoice {
        path: String,
        choice: usize,
    },
    /// The background service: look (`None`), install or repair, or remove.
    Helper(Option<bool>),
    CpuSensor(bool),
    Tool(Tool),
    CheckUpdate {
        beta: bool,
    },
    InstallUpdate(Release),
    Close(Connection),
    /// The hang guard already put things back.
    Released(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Watch {
    #[default]
    Nothing,
    Processes,
    Machine,
    Services,
    Startup,
    Network,
}

/// Something asked for on the Processes page.
pub enum Tool {
    Run {
        line: String,
        admin: bool,
    },
    Locks(String),
    /// Start as SYSTEM or TrustedInstaller.
    RunElevated {
        line: String,
        trusted: bool,
        all: bool,
    },
    /// Ask Windows to start this as another user.
    RunAs(String),
    Threads(u32),
    Signature(String),
    /// Sign out the user of this Windows session.
    SignOut(u32),
    RestartExplorer,
    Modules(u32),
    /// Wait a moment, then choose the program under the pointer.
    PickWindow,
    /// Open the debugger on a process.
    Debug(u32),
    /// Open files, registry keys and everything else it holds.
    Handles(u32),
    Dump {
        pid: u32,
        name: String,
    },
    Window {
        pid: u32,
        action: WindowAction,
    },
    Suspend {
        pid: u32,
        on: bool,
    },
    /// 0 is Low and 4 is High.
    Priority {
        pid: u32,
        level: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tray {
    Open,
    /// Show the window, or hide it if it shows.
    Toggle,
    Monitor,
    AllOff,
    Quit,
}

pub enum Event {
    Facts(Box<conn_core::detail::Facts>),
    Details(HashMap<u32, Info>),
    /// The processes suspended one by one.
    Suspended(Vec<u32>),
    /// A list to read, with its heading.
    Found {
        title: String,
        lines: Vec<String>,
    },
    Machine(Box<Machine>),
    Services(Result<Vec<Service>, String>),
    Startup(Vec<Item>),
    Connections(Vec<Connection>),
    /// The records kept from before, once at start.
    History(Vec<Record>),
    Record(Record),
    /// What happened, for the history.
    Notes(Vec<history::Note>),
    Note(history::Note),
    Sample {
        reading: Reading,
        apps: Vec<App>,
    },
    /// The totals alone, several times a second, and when they were read.
    Pulse {
        pulse: Pulse,
        at: Instant,
    },
    Icons(HashMap<String, Arc<RenderImage>>),
    /// What Windows refused, in words.
    Refused(Vec<String>),
    /// Per app, what is not happening that was asked of Windows.
    Blocked(BTreeMap<String, Vec<String>>),
    /// Per app, whether its graphics limits took, in words.
    GpuStatus(BTreeMap<String, Vec<(bool, String)>>),
    /// One line from the running self test.
    SelfTest(String),
    SelfTestDone,
    /// Limits are gone and the window should show neutral again.
    Cleared(String),
    Notice(String),
    Gpu(Option<String>),
    /// The program the user pointed at.
    Pointed(u32),
    /// The neural processor's name, on PCs that have one.
    Npu(Option<String>),
    /// The power plans and the one that is on.
    Plans(Vec<Plan>, Option<u128>),
    /// The graphics card's power limit, if it can be set.
    CardPower(Option<CardPower>),
    /// How far the card's clock is turned down, if it can be.
    CardClock(Option<CardClock>),
    CpuCeiling(Option<u32>),
    /// `None` when the service is not installed, else whether it runs, and
    /// what went wrong with the last change.
    Helper(Option<bool>, Option<String>),
    /// Per app network bytes in the last second, or why there are none.
    NetUse(Result<HashMap<String, Traffic>, String>),
    /// How many graphics cards there are, and the choice per program path.
    GpuChoices {
        cards: usize,
        choices: HashMap<String, usize>,
    },
    /// Something chosen from the icon beside the clock.
    Tray(Tray),
    Sensor(Sensor),
    Update(updater::State),
}

pub fn start(demo: bool, events: UnboundedSender<Event>) -> Sender<Command> {
    let (commands, inbox) = std::sync::mpsc::channel();
    let again = commands.clone();
    let fast = events.clone();
    std::thread::spawn(move || pulses(demo, &fast));
    std::thread::spawn(move || {
        if demo {
            run_demo(&inbox, &events);
        } else {
            #[cfg(windows)]
            run_real(&inbox, &events, &again);
        }
        drop(again);
    });
    commands
}

/// A reading slower than this is worth knowing about.
#[cfg(windows)]
const SLOW: Duration = Duration::from_millis(500);

/// How often the graphs get a new point.
const PULSE: Duration = Duration::from_millis(250);

/// Set while no graph can be seen.
static FEW_PULSES: AtomicBool = AtomicBool::new(false);

/// Read for the graphs once a second only, while none of them can be seen.
pub fn few_pulses(on: bool) {
    FEW_PULSES.store(on, Ordering::Relaxed);
}

/// A thread of its own, so a slow full reading never makes the graphs stutter.
fn pulses(demo: bool, events: &UnboundedSender<Event>) {
    // Stamped here, so readings keep their spacing if the window is busy.
    let send = |pulse, ago| {
        let now = Instant::now();
        let at = now.checked_sub(ago).unwrap_or(now);
        events.unbounded_send(Event::Pulse { pulse, at }).is_ok()
    };
    if demo {
        // Let the first full readings arrive, then draw a minute of past.
        std::thread::sleep(PULSE);
        for i in (1..=240).rev() {
            send(crate::demo::pulse(-(i as f32) * 0.25), PULSE * i);
        }
    }
    let started = Instant::now();
    let mut pulser = (!demo).then(Pulser::new);
    loop {
        let pulse = match &mut pulser {
            Some(pulser) => pulser.read(),
            None => crate::demo::pulse(started.elapsed().as_secs_f32()),
        };
        if !send(pulse, Duration::ZERO) {
            return;
        }
        std::thread::sleep(if FEW_PULSES.load(Ordering::Relaxed) {
            PULSE * 4
        } else {
            PULSE
        });
    }
}

/// Where per app network numbers come from: Conn's own trace when it runs as
/// administrator, otherwise the background service.
#[cfg(windows)]
enum NetSource {
    Off,
    Own(conn_core::win::nettrace::NetTrace, HashMap<u32, Traffic>),
    Service(conn_core::win::helper::Client, HashMap<u32, Traffic>),
}

#[cfg(windows)]
impl NetSource {
    fn read(&mut self, elevated: bool, apps: &[App]) -> Result<HashMap<String, Traffic>, String> {
        use conn_core::win::{helper, nettrace};
        if matches!(self, Self::Off) {
            *self = if elevated {
                Self::Own(nettrace::NetTrace::start("ConnNetwork")?, HashMap::new())
            } else {
                let client = helper::Client::connect().ok_or(
                    "Per app network use needs administrator, or Conn's background service (Settings).",
                )?;
                Self::Service(client, HashMap::new())
            };
        }
        let (now, before) = match self {
            Self::Own(trace, before) => (trace.totals(), before),
            Self::Service(client, before) => match client.network() {
                Some(now) => (now, before),
                None => {
                    *self = Self::Off;
                    return Err("Conn's background service stopped answering.".to_owned());
                }
            },
            Self::Off => return Ok(HashMap::new()),
        };
        // The first answer has nothing to compare with.
        let first = before.is_empty();
        let mut by_app: HashMap<String, Traffic> = HashMap::new();
        if !first {
            for app in apps {
                for proc in &app.procs {
                    if let Some(total) = now.get(&proc.pid) {
                        let used = total.since(before.get(&proc.pid).copied().unwrap_or_default());
                        by_app.entry(app.key.clone()).or_default().add(used);
                    }
                }
            }
        }
        *before = now;
        Ok(by_app)
    }
}

/// Wait for the next command, or return `None` when the next reading is due.
/// `Err` means the window is gone.
fn next(inbox: &Receiver<Command>, due: Instant) -> Result<Option<Command>, ()> {
    match inbox.recv_timeout(due.saturating_duration_since(Instant::now())) {
        Ok(c) => Ok(Some(c)),
        Err(RecvTimeoutError::Timeout) => Ok(None),
        Err(RecvTimeoutError::Disconnected) => Err(()),
    }
}

fn run_demo(inbox: &Receiver<Command>, events: &UnboundedSender<Event>) {
    let send = |e| events.unbounded_send(e).is_ok();
    send(Event::Gpu(Some("GeForce GTX 1080 Ti".to_owned())));
    // A full minute of past readings, so the graphs start filled.
    for tick in 0..60 {
        let (reading, apps) = crate::demo::sample(tick);
        send(Event::Sample { reading, apps });
        send(Event::Machine(Box::new(crate::demo::machine(tick))));
    }
    send(Event::History(crate::demo::history(now())));
    send(Event::Notes(crate::demo::notes(now())));
    send(Event::Plans(crate::demo::plans(), Some(1)));
    let mut card = CardPower {
        min: 125_000,
        default: 250_000,
        now: 250_000,
    };
    send(Event::CardPower(Some(card)));
    let mut clock = CardClock {
        lower: 0,
        most: 1000,
    };
    send(Event::CardClock(Some(clock)));
    send(Event::CpuCeiling(Some(100)));
    let mut choices = HashMap::new();
    send(Event::GpuChoices {
        cards: 2,
        choices: choices.clone(),
    });
    let mut services = crate::demo::services();
    let mut startup = crate::demo::startup();
    let mut connections = crate::demo::connections();
    let mut watch = Watch::Nothing;
    let mut sensor = false;
    let mut suspended = Vec::new();
    let mut tick = 60;
    let mut due = Instant::now() + Duration::from_secs(1);
    loop {
        match next(inbox, due) {
            Err(()) => return,
            Ok(Some(Command::Watch(w))) => {
                watch = w;
                match watch {
                    Watch::Services => send(Event::Services(Ok(services.clone()))),
                    Watch::Startup => send(Event::Startup(startup.clone())),
                    Watch::Network => {
                        send(Event::NetUse(Ok(crate::demo::net_use())));
                        send(Event::Connections(connections.clone()))
                    }
                    Watch::Processes => {
                        send(Event::Services(Ok(services.clone())));
                        send(Event::Details(crate::demo::details(
                            &crate::demo::sample(tick).1,
                        )))
                    }
                    Watch::Machine | Watch::Nothing => true,
                };
            }
            // Sample mode changes its own lists and nothing on the PC.
            Ok(Some(Command::Service { name, action })) => {
                crate::demo::act(&mut services, &name, action);
                send(Event::Services(Ok(services.clone())));
            }
            Ok(Some(Command::Startup { place, name, on })) => {
                for item in &mut startup {
                    if item.place == place && item.name == name {
                        item.enabled = on;
                    }
                }
                send(Event::Startup(startup.clone()));
            }
            Ok(Some(Command::DeleteStartup { place, name })) => {
                startup.retain(|i| i.place != place || i.name != name);
                send(Event::Startup(startup.clone()));
            }
            Ok(Some(Command::PowerPlan(id))) => {
                send(Event::Plans(crate::demo::plans(), Some(id)));
            }
            Ok(Some(Command::GpuPower(wanted))) => {
                card.now = wanted.unwrap_or(card.default);
                send(Event::CardPower(Some(card)));
            }
            Ok(Some(Command::GpuClock(wanted))) => {
                clock.lower = wanted.unwrap_or(0);
                send(Event::CardClock(Some(clock)));
            }
            Ok(Some(Command::CpuCeiling(wanted))) => {
                send(Event::CpuCeiling(Some(wanted.unwrap_or(100))));
            }
            Ok(Some(Command::ReadFacts)) => {
                send(Event::Facts(Box::new(crate::demo::facts())));
            }
            Ok(Some(Command::Helper(change))) => {
                send(Event::Helper(change.filter(|on| *on), None));
            }
            Ok(Some(Command::GpuChoice { path, choice })) => {
                choices.insert(path.to_lowercase(), choice);
                send(Event::GpuChoices {
                    cards: 2,
                    choices: choices.clone(),
                });
            }
            Ok(Some(Command::AllOff)) => {
                suspended.clear();
                send(Event::Suspended(Vec::new()));
            }
            Ok(Some(Command::Tool(tool))) => match tool {
                Tool::Suspend { pid, on } => {
                    suspended.retain(|p| *p != pid);
                    if on {
                        suspended.push(pid);
                    }
                    send(Event::Suspended(suspended.clone()));
                }
                Tool::Locks(path) => {
                    send(Event::Found {
                        title: format!("Using {path}"),
                        lines: vec!["Sample mode: nothing is checked.".to_owned()],
                    });
                }
                Tool::Modules(_) => {
                    send(Event::Found {
                        title: "Libraries".to_owned(),
                        lines: crate::demo::modules(),
                    });
                }
                Tool::Handles(_) => {
                    send(Event::Found {
                        title: "Open files and handles".to_owned(),
                        lines: crate::demo::handles(),
                    });
                }
                _ => {
                    send(Event::Notice("Sample mode changes nothing.".to_owned()));
                }
            },
            Ok(Some(Command::CheckUpdate { .. })) => {
                send(Event::Update(updater::State::UpToDate));
            }
            Ok(Some(Command::CpuSensor(on))) => {
                sensor = on;
                send(Event::Sensor(if on {
                    Sensor::Reading
                } else {
                    Sensor::Off
                }));
            }
            Ok(Some(Command::Want { wanted, .. })) => {
                send(Event::GpuStatus(crate::demo::gpu_status(&wanted)));
            }
            Ok(Some(Command::SelfTest(_))) => {
                for line in crate::demo::self_test() {
                    send(Event::SelfTest(line));
                }
                send(Event::SelfTestDone);
            }
            Ok(Some(Command::Close(gone))) => {
                connections.retain(|c| *c != gone);
                send(Event::Connections(connections.clone()));
            }
            Ok(Some(_)) => {}
            Ok(None) => {
                due += Duration::from_secs(1);
                let (mut reading, apps) = crate::demo::sample(tick);
                reading.cpu_temperature = sensor.then_some(58.0);
                if tick % history::EVERY == 0 {
                    let moved = crate::demo::net_use();
                    let line = record(
                        now(),
                        &reading,
                        &apps,
                        history::TOP,
                        |a| a.ram / 8,
                        |a| {
                            moved
                                .get(&a.key)
                                .map_or(0.0, |t| (t.sent + t.received) as f64)
                        },
                    );
                    send(Event::Record(line));
                }
                if watch == Watch::Machine {
                    send(Event::Machine(Box::new(crate::demo::machine(tick))));
                }
                tick += 1;
                if !send(Event::Sample { reading, apps }) {
                    return;
                }
            }
        }
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Write down something that happened and show it.
#[cfg(windows)]
fn note(file: &std::path::Path, words: String, time: u64, send: &impl Fn(Event) -> bool) {
    let note = history::Note { time, words };
    let _ = history::append_note(&history::notes_location(file), &note);
    send(Event::Note(note));
}

/// The biggest apps by one reading, leaving out those below `least`.
fn biggest(apps: &[App], least: f64, of: impl Fn(&App) -> f64) -> Vec<(Arc<str>, f32)> {
    let mut found: Vec<(&App, f64)> = apps
        .iter()
        .map(|a| (a, of(a)))
        .filter(|(_, v)| *v >= least)
        .collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found
        .into_iter()
        .take(history::PARTS)
        .map(|(a, v)| (history::intern(&a.name), v as f32))
        .collect()
}

/// `vram` and `net` give one app's graphics memory and network bytes a second.
fn record(
    time: u64,
    reading: &Reading,
    apps: &[App],
    top: usize,
    vram: impl Fn(&App) -> u64,
    net: impl Fn(&App) -> f64,
) -> Record {
    let mut busiest: Vec<&App> = apps.iter().filter(|a| a.cpu >= 0.1).collect();
    busiest.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    Record {
        time,
        cpu: reading.cpu,
        gpu: reading.gpu.unwrap_or(0.0),
        ram: reading.ram,
        vram: reading.vram.unwrap_or(0),
        disk: reading.disk,
        net: reading.net,
        watts: reading.power_watts,
        peaks: None,
        top: busiest
            .iter()
            .take(top)
            .map(|a| (history::intern(&a.name), a.cpu))
            .collect(),
        by_app: [
            biggest(apps, 0.5, |a| f64::from(a.gpu.unwrap_or(0.0))),
            biggest(apps, 1.0, |a| a.ram as f64),
            biggest(apps, 1_048_576.0, |a| vram(a) as f64),
            biggest(apps, 10_000.0, |a| a.disk as f64),
            biggest(apps, 1_000.0, net),
        ],
    }
}

/// Whether a process may be opened and changed: not Windows, security
/// software, a game with anti-cheat or Conn.
#[cfg(windows)]
fn ordinary(apps: &[App], pid: u32) -> bool {
    apps.iter()
        .any(|a| a.kind == conn_core::Kind::App && a.procs.iter().any(|p| p.pid == pid))
}

#[cfg(windows)]
fn run_tool(tool: Tool, shells: Vec<u32>) -> Event {
    use conn_core::win::tools;

    let done = |result: Result<(), String>, words: &str| match result {
        Ok(()) => Event::Notice(words.to_owned()),
        Err(e) => Event::Refused(vec![e]),
    };
    match tool {
        Tool::Run { line, admin } => done(tools::run(&line, admin), &format!("Started {line}")),
        Tool::RestartExplorer => done(
            tools::restart_explorer(&shells),
            "Windows Explorer started again.",
        ),
        Tool::Window { pid, action } => match tools::window_action(pid, action) {
            Ok(()) => Event::Refused(Vec::new()),
            Err(e) => Event::Refused(vec![e]),
        },
        Tool::RunAs(line) => done(tools::run_as_other(&line), &format!("Started {line}")),
        Tool::RunElevated { line, trusted, all } => {
            use conn_core::win::elevate::{self, Level};
            let level = if trusted {
                Level::TrustedInstaller
            } else {
                Level::System
            };
            let outcome = std::env::current_exe()
                .map_err(|e| e.to_string())
                .and_then(|conn| elevate::run(&conn, &line, level, all));
            done(outcome, &format!("Started {line}"))
        }
        Tool::Threads(pid) => match tools::threads(pid) {
            Ok(lines) => Event::Found {
                title: format!("Threads of process {pid}"),
                lines,
            },
            Err(e) => Event::Refused(vec![e]),
        },
        Tool::Signature(path) => Event::Found {
            lines: vec![tools::signature(std::path::Path::new(&path))],
            title: path,
        },
        Tool::SignOut(session) => done(tools::sign_out(session), "Signed that user out."),
        Tool::Locks(path) => match tools::locks(std::path::Path::new(&path)) {
            Ok(found) => Event::Found {
                title: format!("Using {path}"),
                lines: found
                    .into_iter()
                    .map(|(pid, name)| format!("{name} ({pid})"))
                    .collect(),
            },
            Err(e) => Event::Refused(vec![e]),
        },
        Tool::Modules(pid) => match tools::modules(pid) {
            Ok(lines) => Event::Found {
                title: format!("Libraries of process {pid}"),
                lines,
            },
            Err(e) => Event::Refused(vec![e]),
        },
        Tool::Handles(pid) => match conn_core::win::handles::of(pid) {
            Ok(held) => Event::Found {
                title: format!("Open files and handles of process {pid}"),
                lines: handle_lines(&held),
            },
            Err(e) => Event::Refused(vec![e]),
        },
        Tool::PickWindow => match tools::dragged_to() {
            Some(pid) => Event::Pointed(pid),
            None => Event::Refused(vec!["Let go over another program's window.".to_owned()]),
        },
        Tool::Debug(pid) => done(tools::debug(pid), "Opened the debugger."),
        Tool::Dump { pid, name } => {
            let folder = conn_core::journal::data_dir().join("dumps");
            match tools::dump(pid, &name, &folder) {
                Ok(path) => Event::Found {
                    title: "Memory dump saved".to_owned(),
                    lines: vec![path.display().to_string()],
                },
                Err(e) => Event::Refused(vec![format!("Memory dump: {e}")]),
            }
        }
        // Handled by the engine on the worker's own thread.
        Tool::Suspend { .. } | Tool::Priority { .. } => Event::Refused(Vec::new()),
    }
}

/// How many of each kind first, then every handle with its name.
#[cfg(windows)]
fn handle_lines(held: &[conn_core::win::handles::Held]) -> Vec<String> {
    let mut kinds: std::collections::BTreeMap<&str, usize> = Default::default();
    for h in held {
        *kinds.entry(&h.kind).or_default() += 1;
    }
    let counts = kinds
        .iter()
        .map(|(kind, n)| format!("{n} {kind}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut lines = vec![format!("{} in all: {counts}", held.len())];
    lines.extend(
        held.iter()
            .filter(|h| !h.name.is_empty())
            .map(|h| format!("{}: {}", h.kind, h.name)),
    );
    lines
}

/// The self test runs as a program of its own, so that a fault in it cannot
/// take the window with it, and with its own lists and journal.
#[cfg(windows)]
fn self_test(report: &std::path::Path, events: &UnboundedSender<Event>) {
    use std::io::{BufRead, BufReader};
    use std::os::windows::process::CommandExt;
    use std::process::{Command as Program, Stdio};

    let send = |e| events.unbounded_send(e).is_ok();
    let data = std::env::temp_dir().join("conn-selftest-data");
    let child = std::env::current_exe().and_then(|exe| {
        Program::new(exe)
            .args(["--selftest", "--report"])
            .arg(report)
            .env("CONN_DATA", &data)
            .env("CONN_TRACE", "1")
            .stdout(Stdio::piped())
            // No console window.
            .creation_flags(0x0800_0000)
            .spawn()
    });
    match child {
        Ok(mut child) => {
            if let Some(out) = child.stdout.take() {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    send(Event::SelfTest(line));
                }
            }
            let _ = child.wait();
        }
        Err(e) => {
            send(Event::SelfTest(format!("The self test did not start: {e}")));
        }
    }
    let _ = std::fs::remove_dir_all(data);
    send(Event::SelfTestDone);
}

#[cfg(windows)]
fn run_real(inbox: &Receiver<Command>, events: &UnboundedSender<Event>, again: &Sender<Command>) {
    use std::collections::HashSet;

    use conn_core::Sampler;
    use conn_core::journal::Journal;
    use conn_core::win::{self, engine, icon};

    let send = |e| events.unbounded_send(e).is_ok();
    let journal = Journal::default_location();

    // Something was left changed, so the last run did not end cleanly.
    // A frame cap alone is only on the restore list.
    if let Ok(left) = Journal::load(&journal)
        && (!left.is_empty() || engine::has_saved_caps())
    {
        let failed = engine::restore_from(&left, &HashMap::new());
        let _ = Journal::default().save(&journal);
        send(Event::Notice(
            "Conn put back changes left over from last time.".to_owned(),
        ));
        send(Event::Refused(failed));
    }

    let mut guard = crate::guard::Link::start(&journal, again.clone());
    if guard.is_none() {
        send(Event::Notice(
            "The hang guard did not start. Controls still work.".to_owned(),
        ));
    }

    // Read here, before anything is dropped, so a longer history is kept.
    let settings = conn_core::saved::Settings::from_text(
        &std::fs::read_to_string(conn_core::saved::settings_file()).unwrap_or_default(),
    );
    let mut history_file = history::location(&settings.history_folder);
    let mut keep = history::keep_for(settings.history_days);
    let mut top = history::top_for(settings.history_top);
    let mut most = u64::from(settings.history_mb) << 20;
    let kept = history::fit(history::load(&history_file, now(), keep), most);
    // The highest processor and graphics use since the last record.
    let mut peaks = (0.0f32, 0.0f32);
    if history::rewrite(&history_file, &kept).is_err() && !kept.is_empty() {
        send(Event::Notice("History could not be saved.".to_owned()));
    }
    let last = kept.last().map(|r| r.time);
    send(Event::History(kept));
    send(Event::Notes(history::load_notes(
        &history::notes_location(&history_file),
        now(),
        keep,
    )));
    let boot = now().saturating_sub(conn_core::sample::uptime());
    if last.is_some_and(|last| last < boot) {
        note(&history_file, "PC started".to_owned(), boot, &send);
    }
    note(&history_file, "Conn opened".to_owned(), now(), &send);
    let mut recorded = 0;
    let mut lines = 0u64;
    let mut watch = Watch::Nothing;
    let mut ticks = 0u64;

    let mut sampler = Sampler::new();
    send(Event::Gpu(sampler.gpu_name()));
    send(Event::Npu(sampler.npu_name()));
    // The plan that was on before Conn switched, to go back to.
    let mut plan_before = None;
    send(Event::Plans(win::power::list(), win::power::active()));
    send(Event::CardPower(engine::Engine::gpu_power()));
    send(Event::CardClock(engine::Engine::gpu_clock()));
    send(Event::CpuCeiling(engine::Engine::cpu_ceiling()));
    let cards = win::gpupref::cards();
    send(Event::GpuChoices {
        cards,
        choices: win::gpupref::read(),
    });
    let mut engine = engine::Engine::new(journal);
    let mut wanted = BTreeMap::new();
    let mut chosen = Vec::new();
    let mut apps: Vec<App> = Vec::new();
    let mut seen_icons: HashSet<String> = HashSet::new();
    let mut due = Instant::now();
    let elevated = conn_power::process::is_elevated();
    let mut network = NetSource::Off;
    let mut trace_failed = false;
    let mut moved_by: HashMap<String, u64> = HashMap::new();
    let mut counted = Instant::now();
    let mut every = 1;
    // Drive health through the service, asked seldom.
    let mut health: HashMap<String, Option<conn_core::health::Health>> = HashMap::new();
    let mut health_read: Option<Instant> = None;
    loop {
        match next(inbox, due) {
            Err(()) => break,
            Ok(Some(Command::Want {
                wanted: w,
                chosen: c,
            })) => {
                let changed: Vec<&str> = w
                    .iter()
                    .filter(|(key, limits)| wanted.get(*key) != Some(*limits))
                    .map(|(key, _)| key.as_str())
                    .chain(
                        wanted
                            .keys()
                            .filter(|key| !w.contains_key(*key))
                            .map(String::as_str),
                    )
                    .collect();
                if !changed.is_empty() {
                    let words = format!("Limits changed for {}", changed.join(", "));
                    note(&history_file, words, now(), &send);
                }
                wanted = w;
                chosen = c;
                send(Event::Refused(engine.sync(&apps, &wanted, &chosen)));
                send(Event::Blocked(engine.notes().clone()));
                send(Event::GpuStatus(engine.gpu_status(&apps, &wanted)));
            }
            Ok(Some(Command::AllOff)) => {
                note(&history_file, "ALL OFF pressed".to_owned(), now(), &send);
                wanted.clear();
                chosen.clear();
                send(Event::Refused(engine.release_all()));
                send(Event::Blocked(BTreeMap::new()));
                send(Event::GpuStatus(BTreeMap::new()));
                send(Event::Suspended(Vec::new()));
                send(Event::CardPower(engine::Engine::gpu_power()));
                send(Event::CardClock(engine::Engine::gpu_clock()));
                send(Event::CpuCeiling(engine::Engine::cpu_ceiling()));
                if let Some(id) = plan_before.take() {
                    let _ = win::power::set(id);
                    send(Event::Plans(win::power::list(), win::power::active()));
                }
            }
            Ok(Some(Command::Heartbeat)) => {
                if let Some(g) = &mut guard {
                    g.beat();
                }
            }
            Ok(Some(Command::Guard(on))) => {
                if let Some(g) = &mut guard {
                    g.arm(on);
                }
            }
            Ok(Some(Command::GuardEnds(on))) => {
                if let Some(g) = &mut guard {
                    g.end_apps(on);
                }
            }
            Ok(Some(Command::CpuSets(on))) => {
                // Lift everything first, so each limit comes off the way it
                // went on; the next pass puts the limits back.
                send(Event::Refused(engine.release_all()));
                conn_power::apps::use_cpu_sets(on);
            }
            Ok(Some(Command::Rate(seconds))) => every = u64::from(seconds.clamp(1, 10)),
            Ok(Some(Command::History {
                top: t,
                days,
                mb,
                folder,
            })) => {
                let to = history::location(&folder);
                match history::relocate(&history_file, &to) {
                    Ok(()) => history_file = to,
                    Err(e) => {
                        send(Event::Notice(format!("History stayed where it was: {e}")));
                    }
                }
                top = history::top_for(t);
                keep = history::keep_for(days);
                most = u64::from(mb) << 20;
                let kept = history::fit(history::load(&history_file, now(), keep), most);
                let _ = history::rewrite(&history_file, &kept);
                send(Event::History(kept));
                send(Event::Notes(history::load_notes(
                    &history::notes_location(&history_file),
                    now(),
                    keep,
                )));
            }
            Ok(Some(Command::RetryProbes)) => sampler.retry_probes(),
            Ok(Some(Command::End(pids))) => {
                let failed = pids
                    .into_iter()
                    .filter_map(|pid| engine::end(pid).err())
                    .collect();
                send(Event::Refused(failed));
            }
            Ok(Some(Command::Watch(w))) => {
                watch = w;
                match watch {
                    Watch::Processes => {
                        send(Event::Services(win::services::list()));
                        send(Event::Details(sampler.details(&apps)));
                    }
                    Watch::Machine => {
                        send(Event::Machine(Box::new(sampler.machine())));
                    }
                    Watch::Services => {
                        send(Event::Services(win::services::list()));
                    }
                    Watch::Startup => {
                        send(Event::Startup(win::startup::list()));
                    }
                    Watch::Network => {
                        send(Event::Connections(win::net::list()));
                    }
                    Watch::Nothing => {}
                }
                // Once, so that the hardware report has its facts.
                if ticks == 1 && watch != Watch::Machine {
                    send(Event::Machine(Box::new(sampler.machine())));
                }
                // The service is asked only while a page shows the numbers.
                if !elevated && !matches!(watch, Watch::Network | Watch::Processes) {
                    network = NetSource::Off;
                }
            }
            // A service can take seconds to stop, and the guard must keep
            // hearing from this thread, so it gets its own.
            Ok(Some(Command::Service { name, action })) => {
                let events = events.clone();
                std::thread::spawn(move || {
                    if let Err(e) = win::services::act(&name, action) {
                        let _ = events.unbounded_send(Event::Refused(vec![format!("{name}: {e}")]));
                    }
                    let _ = events.unbounded_send(Event::Services(win::services::list()));
                });
            }
            Ok(Some(Command::Startup { place, name, on })) => {
                if let Err(e) = win::startup::set_enabled(place, &name, on) {
                    send(Event::Refused(vec![format!("{name}: {e}")]));
                }
                send(Event::Startup(win::startup::list()));
            }
            Ok(Some(Command::DeleteStartup { place, name })) => {
                if let Err(e) = win::startup::delete(place, &name) {
                    send(Event::Refused(vec![format!("{name}: {e}")]));
                }
                send(Event::Startup(win::startup::list()));
            }
            Ok(Some(Command::CpuSensor(on))) => {
                send(Event::Sensor(sampler.cpu_sensor(on)));
            }
            Ok(Some(Command::Tool(Tool::Suspend { pid, on }))) => {
                if ordinary(&apps, pid)
                    && let Err(e) = engine.set_suspended(pid, on)
                {
                    send(Event::Refused(vec![e]));
                }
                send(Event::Suspended(engine.suspended()));
            }
            Ok(Some(Command::Tool(Tool::Priority { pid, level }))) => {
                if ordinary(&apps, pid)
                    && let Err(e) = engine.set_process_priority(pid, level)
                {
                    send(Event::Refused(vec![e]));
                }
                send(Event::Details(sampler.details(&apps)));
            }
            // These can take seconds, so they have their own threads.
            Ok(Some(Command::Tool(tool))) => {
                let allowed = match &tool {
                    Tool::Modules(pid)
                    | Tool::Handles(pid)
                    | Tool::Debug(pid)
                    | Tool::Dump { pid, .. } => ordinary(&apps, *pid),
                    _ => true,
                };
                if allowed {
                    let shells = apps
                        .iter()
                        .filter(|a| a.key == "explorer.exe")
                        .flat_map(|a| &a.procs)
                        .map(|p| p.pid)
                        .collect();
                    let events = events.clone();
                    std::thread::spawn(move || {
                        let _ = events.unbounded_send(run_tool(tool, shells));
                    });
                }
            }
            // The network can be slow, so these have their own threads.
            Ok(Some(Command::CheckUpdate { beta })) => {
                let events = events.clone();
                std::thread::spawn(move || {
                    let _ = events.unbounded_send(Event::Update(updater::check(beta)));
                });
            }
            Ok(Some(Command::InstallUpdate(release))) => {
                let events = events.clone();
                std::thread::spawn(move || {
                    let report = |state| {
                        let _ = events.unbounded_send(Event::Update(state));
                    };
                    report(updater::install(&release, report));
                });
            }
            Ok(Some(Command::PowerPlan(id))) => {
                let before = win::power::active();
                match win::power::set(id) {
                    Ok(()) => plan_before = plan_before.or(before),
                    Err(e) => {
                        send(Event::Refused(vec![format!("Power plan: {e}")]));
                    }
                }
                send(Event::Plans(win::power::list(), win::power::active()));
            }
            Ok(Some(Command::ReadFacts)) => {
                send(Event::Facts(Box::new(win::facts::read())));
            }
            Ok(Some(Command::SelfTest(report))) => {
                let events = events.clone();
                std::thread::spawn(move || self_test(&report, &events));
            }
            Ok(Some(Command::ClearHistory)) => {
                let _ = std::fs::remove_file(history::notes_location(&history_file));
                send(Event::Notes(Vec::new()));
                if history::rewrite(&history_file, &[]).is_err() {
                    send(Event::Notice("History could not be cleared.".to_owned()));
                }
            }
            Ok(Some(Command::CpuCeiling(wanted))) => {
                if let Err(e) = engine.set_cpu_ceiling(wanted) {
                    send(Event::Refused(vec![format!("Processor ceiling: {e}")]));
                }
                send(Event::CpuCeiling(engine::Engine::cpu_ceiling()));
            }
            Ok(Some(Command::GpuPower(wanted))) => {
                if let Err(e) = engine.set_gpu_power(wanted) {
                    send(Event::Refused(vec![format!("Graphics power: {e}")]));
                }
                send(Event::CardPower(engine::Engine::gpu_power()));
            }
            Ok(Some(Command::GpuClock(wanted))) => {
                if let Err(e) = engine.set_gpu_clock(wanted) {
                    send(Event::Refused(vec![format!("Graphics clock: {e}")]));
                }
                send(Event::CardClock(engine::Engine::gpu_clock()));
            }
            Ok(Some(Command::Allow(games))) => engine.allow(games),
            // Stopping and starting a service takes seconds.
            Ok(Some(Command::Helper(change))) => {
                use conn_core::win::helper;
                let events = events.clone();
                let keep_copy = crate::taskmgr::is_on();
                std::thread::spawn(move || {
                    let done = match change {
                        Some(true) => helper::my_sid()
                            .ok_or_else(|| "Windows did not say who you are.".to_owned())
                            .and_then(|sid| helper::install(&sid)),
                        Some(false) => helper::remove(keep_copy || crate::install::registered()),
                        None => Ok(()),
                    };
                    let _ = events.unbounded_send(Event::Helper(helper::state(), done.err()));
                });
            }
            Ok(Some(Command::GpuChoice { path, choice })) => {
                if let Err(e) = win::gpupref::set(&path, choice) {
                    send(Event::Refused(vec![e]));
                }
                send(Event::GpuChoices {
                    cards,
                    choices: win::gpupref::read(),
                });
            }
            Ok(Some(Command::Close(connection))) => {
                if let Err(e) = win::net::close(&connection) {
                    send(Event::Refused(vec![e]));
                }
                send(Event::Connections(win::net::list()));
            }
            Ok(Some(Command::Released(why))) => {
                wanted.clear();
                chosen.clear();
                engine.forget();
                send(Event::Blocked(BTreeMap::new()));
                note(
                    &history_file,
                    format!("All limits removed: {why}"),
                    now(),
                    &send,
                );
                send(Event::Cleared(why));
            }
            Ok(None) => {
                due = Instant::now() + Duration::from_secs(every);
                let began = Instant::now();
                let (reading, fresh) = sampler.sample();
                apps = fresh;
                // Said by the self test, which needs to know if readings lag.
                if began.elapsed() > SLOW && std::env::var_os("CONN_TRACE").is_some() {
                    send(Event::Notice(format!(
                        "one reading took {:.1} s",
                        began.elapsed().as_secs_f64()
                    )));
                }
                ticks += 1;
                let time = now();
                peaks.0 = peaks.0.max(reading.cpu);
                peaks.1 = peaks.1.max(reading.gpu.unwrap_or(0.0));
                // A clock that jumps means the PC was asleep.
                if recorded != 0 && time > recorded + history::EVERY + 90 {
                    note(&history_file, "PC woke from sleep".to_owned(), time, &send);
                }
                // Each app's network bytes, for the history. Without the rights
                // for a trace of our own, only while a page asks.
                let shown = matches!(watch, Watch::Network | Watch::Processes);
                if shown || (elevated && !trace_failed) {
                    let used = network.read(elevated, &apps);
                    trace_failed = used.is_err();
                    if let Ok(used) = &used {
                        for (key, t) in used {
                            *moved_by.entry(key.clone()).or_default() += t.sent + t.received;
                        }
                    }
                    if shown {
                        send(Event::NetUse(used));
                    }
                }
                if time >= recorded + history::EVERY {
                    recorded = time;
                    let seconds = counted.elapsed().as_secs_f64().max(1.0);
                    counted = Instant::now();
                    let moved = std::mem::take(&mut moved_by);
                    let mut line = record(
                        time,
                        &reading,
                        &apps,
                        top,
                        |a| sampler.vram_of(a),
                        |a| moved.get(&a.key).map_or(0.0, |b| *b as f64 / seconds),
                    );
                    line.peaks = Some(std::mem::take(&mut peaks));
                    // A full disk only means a gap in the history.
                    let _ = history::append(&history_file, &line);
                    send(Event::Record(line));
                    // Every six hours, so the file does not keep growing.
                    lines += 1;
                    if lines.is_multiple_of(6 * 60 * 60 / history::EVERY) {
                        let kept = history::fit(history::load(&history_file, time, keep), most);
                        let _ = history::rewrite(&history_file, &kept);
                    }
                }
                match watch {
                    Watch::Processes => {
                        send(Event::Details(sampler.details(&apps)));
                    }
                    Watch::Machine => {
                        let mut machine = sampler.machine();
                        if !elevated {
                            if health_read.is_none_or(|at| at.elapsed().as_secs() >= 30) {
                                health_read = Some(Instant::now());
                                if let Some(mut service) = win::helper::Client::connect() {
                                    for disk in &machine.disks {
                                        let found = service.health(&disk.mount).flatten();
                                        health.insert(disk.mount.clone(), found);
                                    }
                                }
                            }
                            for disk in &mut machine.disks {
                                disk.health = disk
                                    .health
                                    .or_else(|| health.get(&disk.mount).copied().flatten());
                            }
                        }
                        send(Event::Machine(Box::new(machine)));
                    }
                    Watch::Network => {
                        send(Event::Connections(win::net::list()));
                    }
                    Watch::Services if ticks.is_multiple_of(5) => {
                        send(Event::Services(win::services::list()));
                    }
                    _ => {}
                }
                // New processes of a limited app get the limits too.
                if !wanted.is_empty() {
                    send(Event::Refused(engine.sync(&apps, &wanted, &chosen)));
                    send(Event::Blocked(engine.notes().clone()));
                    send(Event::GpuStatus(engine.gpu_status(&apps, &wanted)));
                }
                let mut icons = HashMap::new();
                for app in &apps {
                    if let Some(exe) = &app.exe
                        && seen_icons.insert(app.key.clone())
                        && let Some(found) = icon::of(exe)
                        && let Some(image) =
                            image::RgbaImage::from_raw(found.width, found.height, found.bgra)
                    {
                        let frame = image::Frame::new(image);
                        icons.insert(app.key.clone(), Arc::new(RenderImage::new(vec![frame])));
                    }
                }
                if !icons.is_empty() {
                    send(Event::Icons(icons));
                }
                if !send(Event::Sample {
                    reading,
                    apps: apps.clone(),
                }) {
                    break;
                }
            }
        }
    }
    engine.release_all();
    if let Some(id) = plan_before {
        let _ = win::power::set(id);
    }
}

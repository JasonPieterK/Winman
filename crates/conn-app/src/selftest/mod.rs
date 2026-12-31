//! "Test my controls": Conn starts its own loads, turns each control on them
//! through the same worker the buttons use, measures what changed and puts
//! everything back. Nothing of yours is limited.
//!
//! A line says PASS only when the number moved. READ BACK means Windows says it
//! holds the setting but the effect was not measured.

mod load;

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::io::AsHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Program, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use conn_core::App;
use conn_core::detail::{Facts, Machine};
use conn_core::limits::{GPU_CLASSES, GPU_HIGH, GPU_LOW, Limits};
use conn_core::thermal::Sensor;
use conn_core::win::present::PresentTrace;
use conn_core::win::{engine, facts, gpupref, tools};
use conn_power::{apps, nvapi, nvml, process};
use futures::channel::mpsc::UnboundedReceiver;

use crate::worker::{self, Command, Event, Watch};

pub use load::run as run_load;

const NO_WINDOW: u32 = 0x0800_0000;
const MB: u64 = 1024 * 1024;
/// The graphics checks draw to these, each its own program to Windows.
const PROFILE_OF_TEST: &str = "Conn self test";

/// One program of the test.
struct Load {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    /// Its file name, which is how Conn knows it.
    key: String,
    exe: PathBuf,
}

impl Load {
    fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_lines(child: &mut Child) -> io::Result<Receiver<String>> {
    let out = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no pipe"))?;
    let (send, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    Ok(lines)
}

/// The test's side of the worker, plus what it last said.
struct Rig {
    commands: Sender<Command>,
    events: UnboundedReceiver<Event>,
    folder: PathBuf,
    apps: Vec<App>,
    refused: Vec<String>,
    status: BTreeMap<String, Vec<(bool, String)>>,
    released: Option<String>,
    /// Readings of Conn's own that lagged.
    slow: Vec<String>,
    /// The hardware readings, as last sent.
    seen: Seen,
    report: Report,
}

#[derive(Default)]
struct Seen {
    machine: Option<Box<Machine>>,
    facts: Option<Box<Facts>>,
    sensor: Option<Sensor>,
    temperature: Option<f32>,
}

struct Report {
    file: Option<std::fs::File>,
    passed: u32,
    failed: u32,
    untested: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Verdict {
    Pass,
    Fail,
    Unclear,
    /// Windows holds the setting; the effect was not measured.
    ReadBack,
    CannotTest,
}

impl Report {
    fn line(&mut self, words: &str) {
        let mut out = io::stdout();
        let _ = writeln!(out, "{words}").and_then(|()| out.flush());
        if let Some(file) = &mut self.file {
            let _ = write!(file, "{words}\r\n");
        }
    }

    fn result(&mut self, name: &str, verdict: Verdict, detail: &str) {
        let word = match verdict {
            Verdict::Pass => {
                self.passed += 1;
                "PASS"
            }
            Verdict::Fail => {
                self.failed += 1;
                "FAIL"
            }
            Verdict::Unclear => {
                self.untested += 1;
                "UNCLEAR"
            }
            Verdict::ReadBack => {
                self.untested += 1;
                "READ BACK"
            }
            Verdict::CannotTest => {
                self.untested += 1;
                "CAN'T TEST"
            }
        };
        self.line(&format!("{word:<11}{name}: {detail}"));
    }
}

fn pass_if(good: bool) -> Verdict {
    if good { Verdict::Pass } else { Verdict::Fail }
}

impl Rig {
    /// Let time pass, keeping the worker and its hang guard fed.
    fn wait(&mut self, time: Duration) {
        let end = Instant::now() + time;
        loop {
            let _ = self.commands.send(Command::Heartbeat);
            while let Ok(event) = self.events.try_recv() {
                match event {
                    Event::Sample { reading, apps } => {
                        self.apps = apps;
                        self.seen.temperature = reading.cpu_temperature;
                    }
                    Event::Machine(machine) => self.seen.machine = Some(machine),
                    Event::Facts(facts) => self.seen.facts = Some(facts),
                    Event::Sensor(sensor) => self.seen.sensor = Some(sensor),
                    Event::Refused(words) => self.refused.extend(words),
                    Event::GpuStatus(status) => self.status = status,
                    Event::Cleared(why) => self.released = Some(why),
                    Event::Notice(words) if words.starts_with("one reading") => {
                        self.slow.push(words);
                    }
                    _ => {}
                }
            }
            if Instant::now() >= end {
                return;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    fn seconds(&mut self, seconds: u64) {
        self.wait(Duration::from_secs(seconds));
    }

    /// Start a copy of Conn under a name of its own and wait until it says so.
    fn load(&mut self, name: &str, args: &[&str]) -> io::Result<(Load, String)> {
        let exe = self.folder.join(name);
        if !exe.exists() {
            std::fs::copy(std::env::current_exe()?, &exe)?;
        }
        let mut child = Program::new(&exe)
            .arg("--load")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .creation_flags(NO_WINDOW)
            .spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("no pipe"))?;
        let lines = read_lines(&mut child)?;
        let mut load = Load {
            child,
            stdin,
            lines,
            key: name.to_lowercase(),
            exe,
        };
        let ready = self.answer(&mut load, "ready", 30)?;
        Ok((load, ready))
    }

    /// The next line of a load, without its first word, which must be `word`.
    fn answer(&mut self, load: &mut Load, word: &str, limit: u64) -> io::Result<String> {
        let end = Instant::now() + Duration::from_secs(limit);
        while Instant::now() < end {
            if let Ok(line) = load.lines.try_recv() {
                return match line.split_once(' ') {
                    Some((first, rest)) if first == word => Ok(rest.to_owned()),
                    None if line == word => Ok(String::new()),
                    _ => Err(io::Error::other(line)),
                };
            }
            self.wait(Duration::from_millis(100));
        }
        Err(io::Error::other(format!(
            "a test program did not answer '{word}'"
        )))
    }

    fn send(load: &mut Load, line: &str) -> io::Result<()> {
        writeln!(load.stdin, "{line}")?;
        load.stdin.flush()
    }

    fn want(&mut self, limits: &[(&Load, Limits)]) {
        let wanted = limits
            .iter()
            .map(|(load, l)| (load.key.clone(), l.clone()))
            .collect();
        self.refused.clear();
        let _ = self.commands.send(Command::Want {
            wanted,
            chosen: Vec::new(),
        });
    }

    fn all_off(&mut self) {
        let _ = self.commands.send(Command::AllOff);
        self.seconds(2);
    }

    /// Processor share of the whole PC and loaded memory of these programs,
    /// asked of Windows directly over three seconds, so that a slow or stale
    /// reading in Conn cannot make a control look as if it worked.
    fn measure(&mut self, pids: &[u32]) -> (f32, u64) {
        let open: Vec<_> = pids.iter().filter_map(|p| apps::open(*p).ok()).collect();
        let before: Vec<_> = open.iter().map(|h| apps::cpu_time(h.as_handle())).collect();
        let began = Instant::now();
        self.wait(Duration::from_secs(3));
        let used: u64 = open
            .iter()
            .zip(before)
            .filter_map(|(h, then)| Some(apps::cpu_time(h.as_handle())?.saturating_sub(then?)))
            .sum();
        // The times come in steps of 100 nanoseconds.
        let whole = began.elapsed().as_secs_f64() * 1e7 * cores() as f64;
        let ram = open
            .iter()
            .filter_map(|h| process::loaded_memory(h.as_handle()).ok())
            .map(|bytes| bytes as u64)
            .sum();
        ((used as f64 / whole * 100.0) as f32, ram)
    }

    fn use_of(&mut self, load: &Load) -> (f32, u64) {
        self.measure(&[load.pid()])
    }

    fn refusals(&self) -> String {
        if self.refused.is_empty() {
            String::new()
        } else {
            format!(" Windows said: {}.", self.refused.join("; "))
        }
    }
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// Read something of a running load.
fn look<T>(
    load: &Load,
    read: impl FnOnce(std::os::windows::io::BorrowedHandle<'_>) -> T,
) -> Option<T> {
    let handle = apps::open(load.pid()).ok()?;
    Some(read(handle.as_handle()))
}

fn processor_checks(rig: &mut Rig) -> io::Result<()> {
    let threads = cores().to_string();
    let (burn, _) = rig.load("conn-load-cpu.exe", &["cpu", &threads])?;
    rig.seconds(3);
    let (before, _) = rig.use_of(&burn);
    if before < 40.0 {
        let why = format!("the PC is busy; the test load only got {before:.0}%");
        rig.report.result("CPU limit", Verdict::CannotTest, &why);
    } else {
        rig.want(&[(
            &burn,
            Limits {
                cpu: 25,
                ..Limits::default()
            },
        )]);
        rig.seconds(3);
        let (capped, _) = rig.use_of(&burn);
        let refused = rig.refusals();
        rig.all_off();
        rig.seconds(2);
        let (after, _) = rig.use_of(&burn);
        let good = capped < 33.0 && after > before * 0.7;
        let detail =
            format!("{before:.0}% used, {capped:.0}% at 25%, {after:.0}% after ALL OFF.{refused}");
        rig.report.result("CPU limit", pass_if(good), &detail);

        if cores() >= 2 {
            rig.want(&[(
                &burn,
                Limits {
                    cores: 1,
                    ..Limits::default()
                },
            )]);
            rig.seconds(3);
            let (one, _) = rig.use_of(&burn);
            let refused = rig.refusals();
            rig.all_off();
            let share = 100.0 / cores() as f32;
            let detail = format!("one core is {share:.0}%, it used {one:.0}%.{refused}");
            rig.report
                .result("Cores", pass_if(one < share + 8.0), &detail);
        }
    }

    // Priority only shows while two programs want the same cores.
    let (other, _) = rig.load("conn-load-cpu2.exe", &["cpu", &threads])?;
    rig.seconds(3);
    let (even, _) = rig.use_of(&other);
    rig.want(&[(
        &other,
        Limits {
            priority: 0,
            ..Limits::default()
        },
    )]);
    rig.seconds(3);
    let (low, _) = rig.use_of(&other);
    let holds = look(&other, apps::class) == Some(Some(0));
    rig.all_off();
    let detail = format!("two equal loads: {even:.0}% before, {low:.0}% at Low priority.");
    rig.report
        .result("CPU priority", pass_if(holds && low < even * 0.6), &detail);

    rig.want(&[(
        &other,
        Limits {
            efficiency: true,
            disk_low: true,
            ..Limits::default()
        },
    )]);
    rig.seconds(2);
    let efficient = look(&other, apps::efficiency) == Some(true);
    let disk = look(&other, apps::io_priority).flatten();
    let refused = rig.refusals();
    rig.all_off();
    for (name, held) in [
        ("Efficiency mode", efficient),
        ("Low disk priority", disk.is_some_and(|level| level < 2)),
    ] {
        let verdict = if held {
            Verdict::ReadBack
        } else {
            Verdict::Fail
        };
        let detail = format!(
            "Windows {} it.{refused}",
            if held { "holds" } else { "does not hold" }
        );
        rig.report.result(name, verdict, &detail);
    }

    rig.want(&[(
        &other,
        Limits {
            paused: true,
            ..Limits::default()
        },
    )]);
    rig.seconds(3);
    let (paused, _) = rig.use_of(&other);
    rig.all_off();
    rig.seconds(2);
    let (resumed, _) = rig.use_of(&other);
    let detail = format!("{paused:.0}% while paused, {resumed:.0}% after.");
    rig.report
        .result("Pause", pass_if(paused < 2.0 && resumed > 10.0), &detail);
    Ok(())
}

fn memory_checks(rig: &mut Rig) -> io::Result<()> {
    let (mut held, _) = rig.load("conn-load-ram.exe", &["memory", "600"])?;
    rig.seconds(3);
    let (_, before) = rig.use_of(&held);
    rig.want(&[(
        &held,
        Limits {
            ram_loaded: Some(256 * MB),
            ..Limits::default()
        },
    )]);
    rig.seconds(3);
    let (_, capped) = rig.use_of(&held);
    let refused = rig.refusals();
    rig.all_off();
    rig.seconds(2);
    let (_, after) = rig.use_of(&held);
    let detail = format!(
        "{} MB in RAM, {} MB at a 256 MB cap, {} MB after.{refused}",
        before / MB,
        capped / MB,
        after / MB
    );
    let good = before > 500 * MB && capped < 320 * MB && after > 500 * MB;
    rig.report.result("RAM in use cap", pass_if(good), &detail);

    rig.want(&[(
        &held,
        Limits {
            ram_total: Some(1024 * MB),
            ..Limits::default()
        },
    )]);
    rig.seconds(2);
    Rig::send(&mut held, "more 800")?;
    let under = rig.answer_line(&mut held)?;
    let refused = rig.refusals();
    rig.all_off();
    Rig::send(&mut held, "more 800")?;
    let after = rig.answer_line(&mut held)?;
    let detail = format!(
        "asking 800 MB more under a 1 GB cap was {}; after ALL OFF it was {}.{refused}",
        if under == "fail" {
            "refused"
        } else {
            "allowed"
        },
        if after == "ok" { "allowed" } else { "refused" }
    );
    rig.report.result(
        "RAM total cap",
        pass_if(under == "fail" && after == "ok"),
        &detail,
    );
    rig.want(&[(
        &held,
        Limits {
            ram_keep: Some(512 * MB),
            ..Limits::default()
        },
    )]);
    rig.seconds(2);
    let kept = look(&held, process::kept_memory)
        .and_then(Result::ok)
        .flatten()
        .map(|bytes| bytes as u64);
    let refused = rig.refusals();
    rig.all_off();
    rig.seconds(1);
    let still = look(&held, process::kept_memory)
        .and_then(Result::ok)
        .flatten();
    let held_on = kept.is_some_and(|bytes| bytes >= 500 * MB) && still.is_none();
    let detail = format!(
        "Windows {} a 512 MB floor, and it is {} after ALL OFF. Whether it stays in RAM when \
         memory runs out is not tested.{refused}",
        if kept.is_some() {
            "holds"
        } else {
            "does not hold"
        },
        if still.is_none() {
            "gone"
        } else {
            "still there"
        }
    );
    rig.report.result(
        "Keep in RAM",
        if held_on {
            Verdict::ReadBack
        } else {
            Verdict::Fail
        },
        &detail,
    );
    rig.report.result(
        "Upload cap",
        Verdict::CannotTest,
        "it needs a real upload to the internet, which the proof test did",
    );
    Ok(())
}

impl Rig {
    fn answer_line(&mut self, load: &mut Load) -> io::Result<String> {
        let end = Instant::now() + Duration::from_secs(30);
        while Instant::now() < end {
            if let Ok(line) = load.lines.try_recv() {
                return Ok(line);
            }
            self.wait(Duration::from_millis(100));
        }
        Err(io::Error::other("a test program did not answer"))
    }

    fn work(&mut self, load: &mut Load, steps: u32) -> io::Result<()> {
        Self::send(load, &format!("load {steps}"))?;
        self.answer(load, "ok", 30).map(drop)
    }

    fn frames(&mut self, load: &mut Load, seconds: u32) -> io::Result<f64> {
        Self::send(load, &format!("go {seconds}"))?;
        self.rate(load)
    }

    fn rate(&mut self, load: &mut Load) -> io::Result<f64> {
        let value = self.answer(load, "fps", 60)?;
        value
            .parse()
            .map_err(|_| io::Error::other("bad frame rate"))
    }

    /// Work per frame that lets one load alone draw about 60 frames a second.
    fn calibrate(&mut self, load: &mut Load) -> io::Result<u32> {
        let mut steps = 200;
        for _ in 0..2 {
            self.work(load, steps)?;
            let rate = self.frames(load, 2)?;
            steps = (f64::from(steps) * rate / 60.0).clamp(10.0, 20_000.0) as u32;
        }
        self.work(load, steps)?;
        Ok(steps)
    }

    fn both(&mut self, first: &mut Load, second: &mut Load) -> io::Result<(f64, f64)> {
        Self::send(first, "go 10")?;
        Self::send(second, "go 10")?;
        Ok((self.rate(first)?, self.rate(second)?))
    }
}

fn share(first: f64, second: f64) -> f64 {
    first / (first + second).max(0.1)
}

/// A move in share smaller than this is noise.
const USEFUL: f64 = 0.10;

struct Graphics {
    software: bool,
}

impl Graphics {
    fn renderer(&self, rig: &mut Rig, name: &str, x: u32) -> io::Result<(Load, String)> {
        let x = x.to_string();
        let mut args = vec!["gpu", x.as_str()];
        if self.software {
            args.push("software");
        }
        rig.load(name, &args)
    }

    /// A software adapter proves only that the checks run.
    fn judged(&self, verdict: Verdict) -> Verdict {
        if self.software {
            Verdict::CannotTest
        } else {
            verdict
        }
    }

    fn note(&self) -> &'static str {
        if self.software {
            " Drawn by Windows without a graphics card, so this shows only that the check runs."
        } else {
            ""
        }
    }
}

fn gpu_priority(rig: &mut Rig, gpu: &Graphics) -> io::Result<()> {
    let (mut first, _) = gpu.renderer(rig, "conn-load-gpu1.exe", 40)?;
    let steps = rig.calibrate(&mut first)?;
    let (mut second, _) = gpu.renderer(rig, "conn-load-gpu2.exe", 400)?;
    rig.work(&mut second, steps)?;
    rig.seconds(2);

    let limits = |level: usize| Limits {
        gpu: level,
        ..Limits::default()
    };
    let even = rig.both(&mut first, &mut second)?;
    rig.want(&[(&first, limits(GPU_HIGH)), (&second, limits(GPU_LOW))]);
    rig.seconds(2);
    let confirmed = look(&first, apps::gpu_class).flatten() == Some(GPU_CLASSES[GPU_HIGH])
        && look(&second, apps::gpu_class).flatten() == Some(GPU_CLASSES[GPU_LOW]);
    let refused = rig.refusals();
    let up_first = rig.both(&mut first, &mut second)?;
    rig.want(&[(&first, limits(GPU_LOW)), (&second, limits(GPU_HIGH))]);
    rig.seconds(2);
    let up_second = rig.both(&mut first, &mut second)?;
    rig.all_off();
    // The card drifts and other programs draw too, so "equal" is measured on
    // both sides of the test.
    let again = rig.both(&mut first, &mut second)?;
    let even = (
        f64::midpoint(even.0, again.0),
        f64::midpoint(even.1, again.1),
    );

    let gain_first = share(up_first.0, up_first.1) - share(even.0, even.1);
    let gain_second = share(up_second.1, up_second.0) - share(even.1, even.0);
    let verdict = match (gain_first >= USEFUL, gain_second >= USEFUL) {
        (true, true) => Verdict::Pass,
        (false, false) => Verdict::Fail,
        _ => Verdict::Unclear,
    };
    let verdict = if confirmed { verdict } else { Verdict::Fail };
    let detail = format!(
        "fps equal {:.0}/{:.0}, first High {:.0}/{:.0}, second High {:.0}/{:.0}. Windows {} the \
         setting.{refused}{}",
        even.0,
        even.1,
        up_first.0,
        up_first.1,
        up_second.0,
        up_second.1,
        if confirmed {
            "confirms"
        } else {
            "did not keep"
        },
        gpu.note()
    );
    rig.report
        .result("GPU priority (High and Low)", gpu.judged(verdict), &detail);

    // What boosting one app alone does, with the other left as it is.
    let even = rig.both(&mut first, &mut second)?;
    rig.want(&[(&first, limits(GPU_HIGH))]);
    rig.seconds(2);
    let high = rig.both(&mut first, &mut second)?;
    rig.all_off();
    let gain = share(high.0, high.1) - share(even.0, even.1);
    let restored = look(&first, apps::gpu_class).flatten() == Some(2);
    let detail = format!(
        "{:.0}/{:.0} to {:.0}/{:.0} fps, {:+.0} points of the card.{}{}",
        even.0,
        even.1,
        high.0,
        high.1,
        gain * 100.0,
        if restored {
            ""
        } else {
            " It was not put back."
        },
        gpu.note()
    );
    let verdict = if !restored {
        Verdict::Fail
    } else if gain >= USEFUL {
        Verdict::Pass
    } else {
        Verdict::Unclear
    };
    rig.report
        .result("GPU priority (High only)", gpu.judged(verdict), &detail);
    Ok(())
}

/// A graphics limit on one app, then the same with Conn killed while it holds.
fn gpu_limit(rig: &mut Rig, gpu: &Graphics) -> io::Result<()> {
    const NAME: &str = "GPU limit (one app)";
    const KILLED: &str = "GPU limit after Conn is killed";
    let (mut load, _) = gpu.renderer(rig, "conn-load-limit.exe", 40)?;
    rig.calibrate(&mut load)?;
    let free = rig.frames(&mut load, 5)?;
    let limits = Limits {
        gpu_cap: Some(30),
        ..Limits::default()
    };
    rig.want(&[(&load, limits)]);
    // The pause is worked out from one reading a second, so give it a few.
    rig.frames(&mut load, 10)?;
    let held = rig.frames(&mut load, 8)?;
    let counted = rig
        .apps
        .iter()
        .find(|a| a.key == load.key)
        .and_then(|a| a.gpu);
    rig.all_off();
    let after = rig.frames(&mut load, 4)?;
    let detail = format!(
        "{free:.0} fps free, {held:.0} at a 30% limit (card counter {}), {after:.0} after ALL OFF.{}",
        counted.map_or_else(|| "none".to_owned(), |g| format!("{g:.0}%")),
        gpu.note()
    );
    // Without a counter that reads the load, there is nothing to hold it to.
    let blind = gpu.software && counted.is_none_or(|g| g < 1.0);
    let verdict = if blind {
        Verdict::CannotTest
    } else {
        // Held well under the limit is as wrong as not held. Software drawing
        // is counted oddly, so there only the pausing is checked.
        let floor = if gpu.software { 0.0 } else { free * 0.12 };
        pass_if(held >= floor && held < free * 0.55 && after > free * 0.8)
    };
    rig.report.result(NAME, verdict, &detail);

    let mut holder = Program::new(std::env::current_exe()?)
        .args(["--selftest-hold", &load.key, "gpu"])
        .env("CONN_DATA", rig.folder.join("hold-gpu"))
        .stdout(Stdio::piped())
        .creation_flags(NO_WINDOW)
        .spawn()?;
    let lines = read_lines(&mut holder)?;
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end && lines.try_recv().is_err() {
        rig.wait(Duration::from_millis(100));
    }
    rig.frames(&mut load, 8)?;
    let held = rig.frames(&mut load, 5)?;
    holder.kill()?;
    let _ = holder.wait();
    rig.seconds(4);
    let after = rig.frames(&mut load, 4)?;
    let detail = format!("{free:.0} fps free, {held:.0} held, {after:.0} after Conn was killed");
    let verdict = if held >= free * 0.7 {
        // The limit did not bite, so this shows nothing about undoing it.
        Verdict::CannotTest
    } else {
        pass_if(after > free * 0.8)
    };
    rig.report.result(KILLED, verdict, &detail);
    Ok(())
}

/// The card's clock turned down, read back from the card under load.
fn clock_limit(rig: &mut Rig, gpu: &Graphics) -> io::Result<()> {
    const NAME: &str = "GPU clock limit";
    let Some(range) = engine::Engine::gpu_clock().filter(|_| !gpu.software) else {
        let why = "no NVIDIA card whose clock Conn can lower";
        rig.report.result(NAME, Verdict::CannotTest, why);
        return Ok(());
    };
    if !process::is_elevated() {
        let why = "run Conn as administrator to include it";
        rig.report.result(NAME, Verdict::CannotTest, why);
        return Ok(());
    }
    let (mut load, _) = gpu.renderer(rig, "conn-load-clock.exe", 40)?;
    rig.work(&mut load, 1500)?;
    let fastest = |rig: &mut Rig, load: &mut Load| -> io::Result<u32> {
        Rig::send(load, "go 8")?;
        let mut most = 0;
        for i in 0..14 {
            rig.wait(Duration::from_millis(500));
            // The first moments are the card waking up.
            if i >= 4 {
                most = most.max(nvml::clock().unwrap_or(0));
            }
        }
        rig.rate(load)?;
        Ok(most)
    };
    let free = fastest(rig, &mut load)?;
    let mhz = range.most.min(500);
    let _ = rig.commands.send(Command::GpuClock(Some(mhz)));
    rig.seconds(2);
    let set = engine::Engine::gpu_clock().map_or(0, |c| c.lower);
    let held = fastest(rig, &mut load)?;
    let _ = rig.commands.send(Command::GpuClock(None));
    rig.seconds(2);
    let back = engine::Engine::gpu_clock().map_or(u32::MAX, |c| c.lower);
    let good = set == mhz && back == range.lower && held + mhz / 2 <= free;
    let detail = format!(
        "{free} MHz under load, {held} MHz turned down by {mhz}; offset {back} again afterwards.{}",
        rig.refusals()
    );
    rig.report.result(NAME, pass_if(good), &detail);
    Ok(())
}

/// The frames check in the app, against the load's own count.
fn frame_count(rig: &mut Rig, gpu: &Graphics) -> io::Result<()> {
    const NAME: &str = "Frames check counting";
    let (mut load, _) = gpu.renderer(rig, "conn-load-count.exe", 40)?;
    rig.work(&mut load, 200)?;
    let trace = match PresentTrace::start("ConnTestFrames") {
        Ok(trace) => trace,
        Err(why) => {
            rig.report.result(NAME, Verdict::CannotTest, &why);
            return Ok(());
        }
    };
    let drawn = rig.frames(&mut load, 6)?;
    // Windows hands the events over about once a second.
    rig.seconds(3);
    let detail;
    let verdict = match trace.take().of(&[load.pid()]) {
        Some(seen) => {
            detail = format!(
                "the program counted {drawn:.0} fps, Conn {:.0} (1% low {:.0})",
                seen.average, seen.low
            );
            pass_if((f64::from(seen.average) - drawn).abs() <= drawn * 0.2)
        }
        None => {
            detail = format!("the program counted {drawn:.0} fps, Conn saw no frames");
            Verdict::Fail
        }
    };
    rig.report.result(NAME, verdict, &detail);
    Ok(())
}

/// Start the load afresh, since the driver reads a cap as a program starts.
fn fresh_fps(rig: &mut Rig, gpu: &Graphics, name: &str) -> io::Result<(Load, f64)> {
    let (mut load, _) = gpu.renderer(rig, name, 40)?;
    rig.work(&mut load, 10)?;
    let fps = rig.frames(&mut load, 4)?;
    Ok((load, fps))
}

fn frame_cap(rig: &mut Rig, gpu: &Graphics, name: &str, title: &str) -> io::Result<()> {
    let (load, before) = fresh_fps(rig, gpu, name)?;
    if before <= 45.0 {
        let why = format!("the load is already held to {before:.0} fps; turn V-Sync off");
        rig.report.result(title, Verdict::CannotTest, &why);
        return Ok(());
    }
    let limits = Limits {
        fps: Some(30),
        ..Limits::default()
    };
    rig.want(&[(&load, limits.clone())]);
    rig.seconds(3);
    if nvapi::stored_cap(name) != Some(30) {
        let why = rig
            .status
            .get(&load.key)
            .and_then(|lines| lines.iter().find(|l| !l.0))
            .map_or_else(
                || "NVIDIA did not keep the setting.".to_owned(),
                |l| l.1.clone(),
            );
        rig.all_off();
        rig.report.result(title, Verdict::Fail, &why);
        return Ok(());
    }
    drop(load);
    let (load, capped) = fresh_fps(rig, gpu, name)?;
    rig.all_off();
    drop(load);
    let (_, after) = fresh_fps(rig, gpu, name)?;
    let good = (24.0..=34.0).contains(&capped) && after > 45.0;
    let detail = format!("{before:.0} fps, {capped:.0} at a 30 cap, {after:.0} after ALL OFF.");
    rig.report.result(title, pass_if(good), &detail);
    Ok(())
}

fn frame_caps(rig: &mut Rig, gpu: &Graphics) -> io::Result<()> {
    const NEW: &str = "Frame cap";
    const KNOWN: &str = "Frame cap on an app NVIDIA already knows";
    if gpu.software || nvapi::stored_cap("conn-load-fps.exe").is_none() && !has_nvidia() {
        for title in [NEW, KNOWN] {
            let why = "needs an NVIDIA card; AMD and Intel frame caps are not built";
            rig.report.result(title, Verdict::CannotTest, why);
        }
        return Ok(());
    }
    frame_cap(rig, gpu, "conn-load-fps.exe", NEW)?;
    // Games and browsers come with a profile of their own. Make one the same
    // way, holding a limit that must come back afterwards.
    let name = "conn-load-fps2.exe";
    if let Err(e) = nvapi::set_frame_cap(PROFILE_OF_TEST, name, 200) {
        let why = format!("could not make a profile to test with: {e}");
        rig.report.result(KNOWN, Verdict::CannotTest, &why);
        return Ok(());
    }
    let done = frame_cap(rig, gpu, name, KNOWN);
    let left = nvapi::stored_cap(name);
    let _ = nvapi::remove_profile(PROFILE_OF_TEST);
    done?;
    let detail = format!("the app's own limit of 200 reads {left:?} afterwards");
    rig.report
        .result("Frame cap restore", pass_if(left == Some(200)), &detail);
    Ok(())
}

fn has_nvidia() -> bool {
    facts::read()
        .gpu
        .iter()
        .any(|(name, _)| *name == "Core clock")
}

fn power_limit(rig: &mut Rig, gpu: &Graphics) -> io::Result<()> {
    const NAME: &str = "GPU power limit";
    let range = engine::Engine::gpu_power();
    let Some(range) = range.filter(|_| !gpu.software) else {
        let why = "no NVIDIA card with a power limit that can be set";
        rig.report.result(NAME, Verdict::CannotTest, why);
        return Ok(());
    };
    if !process::is_elevated() {
        let why = "run Conn as administrator to include it";
        rig.report.result(NAME, Verdict::CannotTest, why);
        return Ok(());
    }
    // The card's lowest, so that the effect shows.
    let target = range.min;
    let (mut load, _) = gpu.renderer(rig, "conn-load-gpu1.exe", 40)?;
    rig.work(&mut load, 6000)?;
    let peak = |rig: &mut Rig, load: &mut Load| -> io::Result<u32> {
        Rig::send(load, "go 8")?;
        let mut most = 0;
        for _ in 0..12 {
            rig.wait(Duration::from_millis(500));
            most = most.max(nvml::draw().unwrap_or(0));
        }
        rig.rate(load)?;
        Ok(most)
    };
    let free = peak(rig, &mut load)?;
    let _ = rig.commands.send(Command::GpuPower(Some(target)));
    rig.seconds(2);
    let now = engine::Engine::gpu_power().map_or(0, |r| r.now);
    let held = peak(rig, &mut load)?;
    let _ = rig.commands.send(Command::GpuPower(None));
    rig.seconds(2);
    let back = engine::Engine::gpu_power().map_or(0, |r| r.now);
    let w = |mw: u32| mw / 1000;
    let kept = now == target && back == range.now;
    let within = held <= target + target / 10;
    let tested = free > target + target / 10;
    let verdict = match (kept && within, tested) {
        (false, _) => Verdict::Fail,
        (true, true) => Verdict::Pass,
        (true, false) => Verdict::ReadBack,
    };
    let detail = format!(
        "the card confirms {} W (asked {} W); under load it drew {} W before and {} W limited; \
         {} W again afterwards.{}",
        w(now),
        w(target),
        w(free),
        w(held),
        w(back),
        if tested {
            ""
        } else {
            " The load never drew more than the limit, so its effect is not shown."
        }
    );
    rig.report.result(NAME, verdict, &detail);
    Ok(())
}

fn card_choice(rig: &mut Rig, gpu: &Graphics) -> io::Result<()> {
    const NAME: &str = "Which graphics card";
    let cards = gpupref::cards();
    let (probe, first) = rig.load("conn-load-card.exe", &["card"])?;
    let exe = probe.exe.to_string_lossy().into_owned();
    drop(probe);
    let choose = |rig: &mut Rig, choice: usize| {
        let _ = rig.commands.send(Command::GpuChoice {
            path: exe.clone(),
            choice,
        });
        rig.seconds(1);
        gpupref::read()
            .get(&exe.to_lowercase())
            .copied()
            .unwrap_or(0)
    };
    let saving = choose(rig, 1);
    let (_, on_saving) = rig.load("conn-load-card.exe", &["card"])?;
    let fast = choose(rig, 2);
    let (_, on_fast) = rig.load("conn-load-card.exe", &["card"])?;
    let cleared = choose(rig, 0);
    if saving != 1 || fast != 2 || cleared != 0 {
        let why = "Windows did not keep or clear the choice";
        rig.report.result(NAME, Verdict::Fail, why);
    } else if cards < 2 || gpu.software {
        let why = format!(
            "this PC has one graphics card ({first}); the choice was saved, read back and removed"
        );
        rig.report.result(NAME, Verdict::CannotTest, &why);
    } else {
        let detail = format!("Power saving drew on {on_saving}, High performance on {on_fast}");
        rig.report
            .result(NAME, pass_if(on_saving != on_fast), &detail);
    }
    Ok(())
}

/// Conn is killed, or freezes, with a limit on. Its hang guard has to take the
/// limit off.
fn lost(rig: &mut Rig, frozen: bool) -> io::Result<()> {
    let name = if frozen {
        "Restore when Conn hangs"
    } else {
        "Restore when Conn is killed"
    };
    let threads = cores().to_string();
    let (burn, _) = rig.load("conn-load-kill.exe", &["cpu", &threads])?;
    rig.seconds(3);
    let (before, _) = rig.use_of(&burn);
    let mut holder = Program::new(std::env::current_exe()?)
        .args(["--selftest-hold", &burn.key])
        .env("CONN_DATA", rig.folder.join("hold"))
        .stdout(Stdio::piped())
        .creation_flags(NO_WINDOW)
        .spawn()?;
    let lines = read_lines(&mut holder)?;
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end && lines.try_recv().is_err() {
        rig.wait(Duration::from_millis(100));
    }
    rig.seconds(3);
    let (capped, _) = rig.use_of(&burn);
    if frozen {
        // Every thread stops, so no more beats reach the guard.
        process::set_paused(holder.as_handle(), true).map_err(io::Error::other)?;
        rig.seconds(8);
    } else {
        holder.kill()?;
        let _ = holder.wait();
        rig.seconds(5);
    }
    let (after, _) = rig.use_of(&burn);
    if frozen {
        let _ = holder.kill();
        let _ = holder.wait();
    }
    let happened = if frozen { "froze" } else { "was killed" };
    let detail =
        format!("{before:.0}% used, {capped:.0}% limited, {after:.0}% after Conn {happened}");
    if before < 40.0 {
        rig.report.result(name, Verdict::CannotTest, &detail);
    } else {
        rig.report.result(
            name,
            pass_if(capped < 33.0 && after > before * 0.7),
            &detail,
        );
    }
    Ok(())
}

/// The second Conn of [`lost`]: hold one limit until it is killed.
pub fn hold(key: &str, what: &str) {
    crate::sys::run_ahead();
    let (send, events) = futures::channel::mpsc::unbounded();
    let commands = worker::start(false, send);
    let mut rig = Rig {
        commands,
        events,
        folder: std::env::temp_dir(),
        apps: Vec::new(),
        refused: Vec::new(),
        status: BTreeMap::new(),
        released: None,
        slow: Vec::new(),
        seen: Seen::default(),
        report: Report {
            file: None,
            passed: 0,
            failed: 0,
            untested: 0,
        },
    };
    rig.seconds(3);
    let limits = if what == "gpu" {
        Limits {
            gpu_cap: Some(10),
            ..Limits::default()
        }
    } else {
        Limits {
            cpu: 25,
            ..Limits::default()
        }
    };
    let _ = rig.commands.send(Command::Want {
        wanted: BTreeMap::from([(key.to_owned(), limits)]),
        chosen: Vec::new(),
    });
    rig.seconds(2);
    rig.report.line("held");
    // The test kills this long before the time is up.
    rig.seconds(90);
}

/// Read what only this PC's own hardware can answer. A reading that is not
/// there is not a failure: not every board or driver gives each one.
fn hardware(rig: &mut Rig) -> io::Result<()> {
    let _ = rig.commands.send(Command::CpuSensor(true));
    let _ = rig.commands.send(Command::Watch(Watch::Machine));
    let _ = rig.commands.send(Command::ReadFacts);
    // Disks and sensors are asked seldom; give each a turn.
    rig.seconds(12);
    let _ = rig.commands.send(Command::Watch(Watch::Nothing));
    let seen = std::mem::take(&mut rig.seen);
    let why = seen
        .sensor
        .map_or("The sensor did not answer.", Sensor::words);
    let m = seen.machine.map(|m| *m).unwrap_or_default();
    let report = &mut rig.report;
    let mut say = |name: &str, found: Option<String>, missing: &str| match found {
        Some(words) => report.result(name, Verdict::Pass, &words),
        None => report.result(name, Verdict::CannotTest, missing),
    };
    let degrees = |list: Vec<f32>| {
        (!list.is_empty()).then(|| {
            let words: Vec<String> = list.iter().map(|d| format!("{d:.0}")).collect();
            format!("{} °C", words.join(", "))
        })
    };
    say(
        "Processor temperature",
        seen.temperature.map(|c| format!("{c:.0} °C")),
        why,
    );
    say("Core temperatures", degrees(m.core_temps), why);
    say(
        "Power limits",
        m.power_limits.map(|p| {
            let watts =
                |w: Option<f32>| w.map_or_else(|| "off".to_owned(), |w| format!("{w:.0} W"));
            format!(
                "long {}, short {}, design {}",
                watts(p.long),
                watts(p.short),
                watts(p.design)
            )
        }),
        "Read on Intel processors only.",
    );
    say(
        "Memory timings",
        m.timings.first().map(|(channel, t)| {
            format!(
                "channel {channel}: {}-{}-{}-{} at {} MT/s",
                t.cl, t.rcd_read, t.rp, t.ras, t.speed
            )
        }),
        why,
    );
    say(
        "Memory module temperature",
        degrees(m.dimm_temps.iter().map(|(_, d)| *d).collect()),
        "No module answered. Many have no sensor.",
    );
    say(
        "Fans",
        (!m.fans.is_empty()).then(|| format!("{} turning, chip {}", m.fans.len(), m.fan_chip)),
        "The board's chip is not one Conn knows, or no driver.",
    );
    say(
        "Graphics card sensors",
        m.gpu_temperature.map(|c| {
            format!(
                "{c:.0} °C, {} W, fan {} RPM",
                m.gpu_power.map_or(0.0, f32::round),
                m.gpu_fan.unwrap_or(0)
            )
        }),
        "The card gave none, or it is asleep.",
    );
    say(
        "Memory lists",
        m.lists.map(|(a, b, c)| {
            format!(
                "modified {} MB, standby {} MB, free {} MB",
                a >> 20,
                b >> 20,
                c >> 20
            )
        }),
        "Windows did not count them.",
    );
    for disk in &m.disks {
        say(
            &format!("Drive health of {}", disk.mount),
            disk.health.map(|h| {
                format!(
                    "{} h powered on, {}% used",
                    h.power_on_hours,
                    h.used.map_or_else(|| "?".to_owned(), |u| u.to_string())
                )
            }),
            "No answer. It may need administrator rights.",
        );
    }
    let board = seen.facts.map(|f| f.board).unwrap_or_default();
    say(
        "Motherboard",
        (!board.0.is_empty()).then(|| format!("{}, firmware {}", board.0, board.1)),
        "Windows did not name it.",
    );
    Ok(())
}

/// A browser is many programs, some walled off. Only run when the browser is
/// closed, so that nothing of yours is limited.
fn browser(rig: &mut Rig) -> io::Result<()> {
    const NAME: &str = "Limits on a whole browser";
    let found = [
        (
            "ProgramFiles",
            r"Google\Chrome\Application\chrome.exe",
            "chrome.exe",
        ),
        (
            "ProgramFiles(x86)",
            r"Microsoft\Edge\Application\msedge.exe",
            "msedge.exe",
        ),
    ]
    .into_iter()
    .find_map(|(variable, tail, key)| {
        let exe = PathBuf::from(std::env::var_os(variable)?).join(tail);
        let running = rig.apps.iter().any(|a| a.key == key);
        (exe.exists() && !running).then_some((exe, key))
    });
    let Some((exe, key)) = found else {
        let why = "Chrome and Edge are open or missing; close one of them to include this";
        rig.report.result(NAME, Verdict::CannotTest, why);
        return Ok(());
    };
    let profile = rig.folder.join("browser");
    std::fs::create_dir_all(&profile)?;
    let page = profile.join("busy.html");
    std::fs::write(
        &page,
        "<script>const s='for(;;){}';const u=URL.createObjectURL(new Blob([s]));\
         for(let i=0;i<8;i++)new Worker(u);</script>",
    )?;
    let mut child = Program::new(exe)
        .args([
            "--headless=new",
            "--no-first-run",
            "--disable-background-mode",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(format!(
            "file:///{}",
            page.display().to_string().replace('\\', "/")
        ))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut before = (0.0, 0);
    for _ in 0..15 {
        let pids = tools::named(key);
        before = rig.measure(&pids);
        if before.0 > 45.0 {
            break;
        }
    }
    // Well under what it has now, so that holding it shows.
    let cap = (before.1 * 6 / 10).max(200 * MB);
    let limits = Limits {
        cpu: 25,
        ram_loaded: Some(cap),
        ..Limits::default()
    };
    rig.refused.clear();
    let _ = rig.commands.send(Command::Want {
        wanted: BTreeMap::from([(key.to_owned(), limits)]),
        chosen: Vec::new(),
    });
    rig.seconds(10);
    let pids = tools::named(key);
    let count = pids.len();
    let after = rig.measure(&pids);
    let refused = rig.refusals();
    rig.all_off();
    let _ = Program::new("taskkill")
        .args(["/T", "/F", "/PID", &child.id().to_string()])
        .creation_flags(NO_WINDOW)
        .output();
    let _ = child.wait();
    let detail = format!(
        "{key}, {count} processes: {:.0}% and {} MB before, {:.0}% and {} MB under a 25% CPU and \
         {} MB cap.{refused}",
        before.0,
        before.1 / MB,
        after.0,
        after.1 / MB,
        cap / MB
    );
    if before.0 < 45.0 {
        rig.report.result(NAME, Verdict::CannotTest, &detail);
    } else {
        // Shared pages count in every process, so the sum can sit above the cap.
        let ram_held = before.1 <= cap || (after.1 < before.1 && after.1 < cap * 3 / 2);
        rig.report
            .result(NAME, pass_if(after.0 < 40.0 && ram_held), &detail);
    }
    Ok(())
}

fn check(rig: &mut Rig, name: &str, test: impl FnOnce(&mut Rig) -> io::Result<()>) {
    rig.report.line(&format!("... testing {name}"));
    if let Err(e) = test(rig) {
        rig.all_off();
        rig.report
            .result(name, Verdict::Fail, &format!("the check stopped: {e}"));
    }
}

fn run_all(report: Report, folder: &Path, software: bool) -> u32 {
    let (send, events) = futures::channel::mpsc::unbounded();
    let commands = worker::start(false, send);
    let mut rig = Rig {
        commands,
        events,
        folder: folder.to_path_buf(),
        apps: Vec::new(),
        refused: Vec::new(),
        status: BTreeMap::new(),
        released: None,
        slow: Vec::new(),
        seen: Seen::default(),
        report,
    };
    // The loads are busy on purpose; that is not a hang.
    let _ = rig.commands.send(Command::Guard(false));
    rig.seconds(3);
    // Ask a load which card Windows would give it.
    let card = match rig.load("conn-load-card.exe", &["card", "hags"]) {
        Ok((_, name)) => name,
        Err(_) => "none".to_owned(),
    };
    let software = software || card.contains("Microsoft Basic");
    rig.report.line(&format!(
        "Conn {} self test. {}, {}, {} logical cores, graphics: {card}, administrator: {}.",
        env!("CARGO_PKG_VERSION"),
        conn_core::system_name(),
        conn_core::processor_name(),
        cores(),
        if process::is_elevated() { "yes" } else { "no" }
    ));
    let gpu = Graphics { software };
    check(&mut rig, "CPU controls", processor_checks);
    check(&mut rig, "RAM controls", memory_checks);
    check(&mut rig, "Frames check counting", |rig| {
        frame_count(rig, &gpu)
    });
    check(&mut rig, "GPU priority", |rig| gpu_priority(rig, &gpu));
    check(&mut rig, "Frame cap", |rig| frame_caps(rig, &gpu));
    check(&mut rig, "GPU power limit", |rig| power_limit(rig, &gpu));
    check(&mut rig, "GPU clock limit", |rig| clock_limit(rig, &gpu));
    check(&mut rig, "GPU limit", |rig| gpu_limit(rig, &gpu));
    check(&mut rig, "Which graphics card", |rig| {
        card_choice(rig, &gpu)
    });
    check(&mut rig, "Browser", browser);
    check(&mut rig, "Restore", |rig| lost(rig, false));
    // The second Conn keeps its own hang guard on.
    check(&mut rig, "Hang", |rig| lost(rig, true));
    check(&mut rig, "Hardware", hardware);
    rig.all_off();
    let leftover = engine::has_saved_caps() || rig.released.is_some();
    let detail = match &rig.released {
        Some(why) => format!("the hang guard stepped in: {why}"),
        None if leftover => "a frame cap is still on the list".to_owned(),
        None => "no saved change is left".to_owned(),
    };
    rig.report.result("ALL OFF", pass_if(!leftover), &detail);
    let summary = format!(
        "{} passed, {} failed, {} not proven or not testable here.",
        rig.report.passed, rig.report.failed, rig.report.untested
    );
    rig.report.line(&summary);
    if let Some(slowest) = rig.slow.iter().max() {
        let words = format!(
            "Conn's own readings lagged {} times under load; the slowest: {slowest}.",
            rig.slow.len()
        );
        rig.report.line(&words);
    }
    rig.report.failed
}

/// `conn --selftest [--report <file>] [--software]`. Returns the exit code.
pub fn run(args: &[String]) -> i32 {
    let file = args
        .iter()
        .position(|a| a == "--report")
        .and_then(|i| args.get(i + 1));
    let folder = std::env::temp_dir().join(format!("conn-selftest-{}", std::process::id()));
    // Its own lists and journal, so the real app's are never touched.
    if std::env::var_os("CONN_DATA").is_none() {
        let again = std::env::current_exe().and_then(|exe| {
            Program::new(exe)
                .arg("--selftest")
                .args(args)
                .env("CONN_DATA", folder.join("data"))
                .env("CONN_TRACE", "1")
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
        });
        let _ = std::fs::remove_dir_all(&folder);
        return again.map_or(2, |status| status.code().unwrap_or(2));
    }
    if std::fs::create_dir_all(&folder).is_err() {
        return 2;
    }
    let report = Report {
        file: file.and_then(|path| std::fs::File::create(path).ok()),
        passed: 0,
        failed: 0,
        untested: 0,
    };
    crate::sys::run_ahead();
    let failed = run_all(report, &folder, args.iter().any(|a| a == "--software"));
    let _ = std::fs::remove_dir_all(&folder);
    i32::from(failed > 0)
}

//! The test itself: each control is applied, measured, lifted and measured
//! again.

use std::io::{self, Write};
use std::os::windows::io::{AsHandle, BorrowedHandle};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use conn_power::job::Job;
use conn_power::process::{self, Priority};
use conn_power::restore::RestoreList;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_ANY, RegGetValueW};
use windows::core::HSTRING;

use crate::gpu;
use crate::guard::{heartbeat, log_path};
use crate::pressure;
use crate::report::{Outcome, Report};
use crate::verdict;
use crate::worker::Worker;

const MIB: usize = 1024 * 1024;
const ANSWER: Duration = Duration::from_secs(20);

pub type Checked = Result<(Outcome, String), Box<dyn std::error::Error>>;

struct Options {
    /// Every check. Without it, only the ones still in question.
    all: bool,
    ci: bool,
    net: bool,
    gpu: bool,
}

const WARNING: &str = "
============================================================
  CONN PROOF TEST - READ THIS FIRST

  This test slows programs down, FILLS YOUR RAM and can HANG
  THE PC. Windows can freeze or crash. UNSAVED WORK CAN BE LOST.
  Save your work and close other programs now.

  It only limits its own test programs. It does not overclock.
  With --all, it also sends up to 25 MB of zeros to
  speed.cloudflare.com (skip with --no-net).
============================================================
";

const PRESSURE_WARNING: &str = "
!! NEXT: THE FULL RAM TEST !!
Your RAM is filled for up to a minute. The PC can get very slow, and
other programs can stay slow for a while after. Close big programs.
";

const HANG_WARNING: &str = "
!! NEXT: THE PC HANG TEST !!
The mouse and screen can stutter or freeze for up to 30 seconds.
If it never comes back, hold the power button.
";

fn confirmed(options: &Options, question: &str) -> bool {
    if options.ci {
        return true;
    }
    print!("{question}");
    let mut answer = String::new();
    io::stdout().flush().is_ok()
        && io::stdin().read_line(&mut answer).is_ok()
        && answer.trim() == "YES"
}

pub fn restore_only() -> ExitCode {
    let failed = RestoreList::default_location().restore_all();
    if failed.is_empty() {
        println!("Nothing left changed.");
        ExitCode::SUCCESS
    } else {
        for f in failed {
            println!("Could not restore {f}");
        }
        println!("Try again as administrator.");
        ExitCode::FAILURE
    }
}

pub fn run(args: &[String]) -> ExitCode {
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let options = Options {
        all: has("--all"),
        ci: has("--ci"),
        net: !has("--no-net"),
        gpu: !has("--no-gpu"),
    };
    gpu::SOFTWARE.store(has("--warp"), Ordering::Relaxed);
    println!("{WARNING}");
    if !confirmed(&options, "Type YES and press Enter to start: ") {
        println!("Nothing was changed.");
        return ExitCode::SUCCESS;
    }

    let mut report = Report::default();
    let list = RestoreList::default_location();
    for problem in list.restore_all() {
        report.note(format!("Left over from before, not restored: {problem}"));
    }
    system_info(&mut report);

    if options.all {
        check(&mut report, "CPU cap", cpu_cap);
        check(&mut report, "RAM cap (reserve)", memory_cap);
        check(&mut report, "RAM cap (loaded)", loaded_cap);
        if options.net {
            check(&mut report, "Upload cap", upload_cap);
        } else {
            report.result("Upload cap", Outcome::Skipped, "--no-net");
        }
    }
    if options.gpu {
        gpu::run(&mut report, &list, !options.ci);
    } else {
        report.result("GPU checks", Outcome::Skipped, "--no-gpu");
    }
    println!("{PRESSURE_WARNING}");
    if confirmed(&options, "Type YES to run it, or press Enter to skip: ") {
        pressure::run(&mut report);
    } else {
        report.result("RAM under pressure", Outcome::Skipped, "you skipped it");
    }
    if options.all {
        check(&mut report, "Restore: Conn killed", || conn_dies(false));
        check(&mut report, "Restore: Conn frozen", || conn_dies(true));
        println!("{HANG_WARNING}");
        if confirmed(&options, "Type YES to run it, or press Enter to skip: ") {
            check(&mut report, "Hang guard: PC hang", pc_hang);
        } else {
            report.result("Hang guard: PC hang", Outcome::Skipped, "you skipped it");
        }
    }
    match list.entries() {
        Ok(e) if e.is_empty() => {
            report.result("Nothing left changed", Outcome::Pass, "restore list empty");
        }
        _ => report.result(
            "Nothing left changed",
            Outcome::Fail,
            "run: conn-proof.exe restore",
        ),
    }

    let path = report_path();
    match report.save(&path) {
        Ok(()) => println!("\nReport saved: {}", path.display()),
        Err(e) => println!("\nCould not save the report: {e}"),
    }
    if options.ci {
        println!("{}", report.annotation());
    } else {
        print!("Send back conn-proof-report.txt. Press Enter to close.");
        let _ = io::stdout().flush();
        let _ = io::stdin().read_line(&mut String::new());
    }
    if report.failed() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn report_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default()
        .join("conn-proof-report.txt")
}

pub fn check(report: &mut Report, name: &str, test: impl FnOnce() -> Checked) {
    println!("... testing: {name}");
    match test() {
        Ok((outcome, detail)) => report.result(name, outcome, &detail),
        Err(e) => report.result(name, Outcome::Fail, &e.to_string()),
    }
}

fn registry_value(key: &str, value: &str) -> Option<Vec<u8>> {
    let mut data = vec![0u8; 256];
    let mut size = 256u32;
    // SAFETY: `data` holds `size` bytes and the strings live through the call.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_ANY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    status.is_ok().then(|| {
        data.truncate(size as usize);
        data
    })
}

fn system_info(report: &mut Report) {
    let build = registry_value(
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "CurrentBuildNumber",
    )
    .map_or_else(
        || "unknown".to_owned(),
        |b| {
            let wide: Vec<u16> = b
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_le_bytes(c))
                .take_while(|&c| c != 0)
                .collect();
            String::from_utf16_lossy(&wide)
        },
    );
    let hags = registry_value(
        r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers",
        "HwSchMode",
    )
    .and_then(|b| b.first().copied());
    report.note(format!(
        "conn-proof {}. Windows build {build}, {} logical cores, {:.1} GB RAM, \
         administrator: {}, hardware GPU scheduling: {}",
        env!("CARGO_PKG_VERSION"),
        cores(),
        process::total_ram() as f64 / 1e9,
        if process::is_elevated() { "yes" } else { "no" },
        match hags {
            Some(2) => "on",
            Some(1) => "off",
            _ => "not set",
        },
    ));
}

fn cores() -> usize {
    thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

/// Share of the whole PC's CPU that a program uses over `time`.
fn cpu_use(program: BorrowedHandle<'_>, time: Duration) -> windows::core::Result<f64> {
    let before = process::cpu_time(program)?;
    let start = Instant::now();
    thread::sleep(time);
    let used = process::cpu_time(program)?.saturating_sub(before);
    Ok(used.as_secs_f64() / (start.elapsed().as_secs_f64() * cores() as f64))
}

fn settle() {
    thread::sleep(Duration::from_secs(1));
}

fn percent(share: f64) -> String {
    format!("{:.0}%", share * 100.0)
}

fn cpu_cap() -> Checked {
    let measure = Duration::from_secs(3);
    let mut burner = Worker::own(&["burn", "20", &cores().to_string()])?;
    let job = Job::create(None)?;
    job.assign(burner.child.as_handle())?;
    burner.send("go")?;
    settle();
    let before = cpu_use(burner.child.as_handle(), measure)?;
    job.cpu_cap(Some(25))?;
    settle();
    let capped = cpu_use(burner.child.as_handle(), measure)?;
    job.cpu_cap(None)?;
    settle();
    let after = cpu_use(burner.child.as_handle(), measure)?;
    Ok((
        verdict::cpu_cap(before, capped, after),
        format!(
            "before {}, capped at 25% {}, lifted {}",
            percent(before),
            percent(capped),
            percent(after)
        ),
    ))
}

fn ask(worker: &mut Worker, line: &str) -> io::Result<bool> {
    worker.send(line)?;
    match worker.expect("ok", ANSWER) {
        Ok(_) => Ok(true),
        Err(e) if e.to_string() == "fail" => Ok(false),
        Err(e) => Err(e),
    }
}

fn memory_cap() -> Checked {
    let mut program = Worker::own(&["mem"])?;
    let job = Job::create(None)?;
    job.assign(program.child.as_handle())?;
    job.memory_cap(Some(256 * MIB))?;
    let big_refused = !ask(&mut program, "alloc 512")?;
    let small_works = ask(&mut program, "alloc 64")?;
    job.memory_cap(None)?;
    let big_after = ask(&mut program, "alloc 512")?;
    let ok = big_refused && small_works && big_after;
    Ok((
        if ok { Outcome::Pass } else { Outcome::Fail },
        format!(
            "cap 256 MB: 512 MB refused {big_refused}, 64 MB works {small_works}, \
             lifted 512 MB works {big_after}"
        ),
    ))
}

fn loaded_mb(program: &Worker) -> windows::core::Result<usize> {
    Ok(process::loaded_memory(program.child.as_handle())? / MIB)
}

fn loaded_cap() -> Checked {
    let mut program = Worker::own(&["mem"])?;
    process::cap_loaded_memory(program.child.as_handle(), 64 * MIB)?;
    ask(&mut program, "touch 256")?;
    let capped = loaded_mb(&program)?;
    process::release_loaded_memory(program.child.as_handle())?;
    ask(&mut program, "walk")?;
    let after = loaded_mb(&program)?;
    let ok = capped <= 96 && after >= 200;
    Ok((
        if ok { Outcome::Pass } else { Outcome::Fail },
        format!("used 256 MB: capped at 64 MB held {capped} MB, lifted held {after} MB"),
    ))
}

fn send_rate(program: &mut Worker, bytes: usize) -> io::Result<f64> {
    program.send(&format!("send {bytes}"))?;
    let rate = program.expect("rate", Duration::from_secs(150))?;
    rate.parse().map_err(|_| io::Error::other("bad rate"))
}

/// A fresh upload program inside its own job.
fn uploader() -> Result<(Worker, Job), Box<dyn std::error::Error>> {
    let program = Worker::own(&["upload"])?;
    let job = Job::create(None)?;
    job.assign(program.child.as_handle())?;
    Ok((program, job))
}

fn upload_cap() -> Checked {
    let (mut program, job) = uploader()?;
    let first = 4 * MIB;
    let before = match send_rate(&mut program, first) {
        Ok(rate) => rate,
        Err(e) => {
            let why = format!("could not upload to {}: {e}", crate::net::HOST);
            return Ok((Outcome::Skipped, why));
        }
    };
    // At most 1 MB/s and six seconds of it, so the whole check stays small.
    let cap = (before / 4.0).clamp(50_000.0, 1_000_000.0);
    let test_bytes = (cap * 6.0) as usize;
    let kb = |rate: f64| (rate / 1000.0).round();
    let line = |capped: f64, after: f64| {
        format!(
            "KB/s: before {}, cap {} gave {}, lifted {}",
            kb(before),
            kb(cap),
            kb(capped),
            kb(after)
        )
    };

    // First on a program that is already sending.
    if let Err(e) = job.upload_cap(Some(cap as u64)) {
        return Ok((
            Outcome::Dropped,
            format!("Windows refused: {}", e.message()),
        ));
    }
    let running = send_rate(&mut program, test_bytes)?;
    job.upload_cap(None)?;
    let after = send_rate(&mut program, first)?;
    if verdict::upload_cap(before, cap, running, after) == Outcome::Pass {
        return Ok((Outcome::Pass, line(running, after)));
    }

    // Then with the cap in place before the program first connects.
    let (mut fresh, job) = uploader()?;
    job.upload_cap(Some(cap as u64))?;
    let early = send_rate(&mut fresh, test_bytes)?;
    job.upload_cap(None)?;
    settle();
    let mut after = send_rate(&mut fresh, first)?;
    if after < cap * 2.0 {
        thread::sleep(Duration::from_secs(5));
        after = send_rate(&mut fresh, first)?;
    }
    if verdict::upload_cap(before, cap, early, after) == Outcome::Pass {
        let detail = format!(
            "only if set before the app connects. {}",
            line(early, after)
        );
        return Ok((Outcome::Pass, detail));
    }
    if early <= cap * 1.35 {
        let detail = format!(
            "slowed, but speed stayed low after lifting. {}",
            line(early, after)
        );
        return Ok((Outcome::Unclear, detail));
    }
    Ok((
        Outcome::Dropped,
        format!(
            "Windows took the setting but did not slow it. Running app {}; new app {}",
            kb(running),
            line(early, after)
        ),
    ))
}

fn job_name(tag: &str) -> String {
    format!("conn-proof-{tag}-{}", std::process::id())
}

fn guard_log(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// A stand-in for Conn caps a program, then dies or freezes. The guard must
/// give the program its CPU back.
fn conn_dies(freeze: bool) -> Checked {
    let name = job_name(if freeze { "frozen" } else { "killed" });
    let log = log_path(&name);
    let _ = std::fs::remove_file(&log);
    let mut conn = Worker::own(&["controller", &name])?;
    let pid: u32 = conn
        .expect("burner", ANSWER)?
        .parse()
        .map_err(|_| io::Error::other("bad process id"))?;
    let program = process::open_own(pid)?;
    settle();
    let capped = cpu_use(program.as_handle(), Duration::from_secs(2))?;
    if freeze {
        conn.send("freeze")?;
    } else {
        conn.child.kill()?;
    }
    thread::sleep(Duration::from_secs(5));
    let freed = cpu_use(program.as_handle(), Duration::from_secs(2));
    let _ = process::end(program.as_handle());
    let freed = freed?;
    let ok = capped <= 0.2 && freed >= 0.5;
    let _ = std::fs::remove_file(&log);
    Ok((
        if ok { Outcome::Pass } else { Outcome::Fail },
        format!(
            "CPU capped at 10% {}, after the guard let go {}",
            percent(capped),
            percent(freed)
        ),
    ))
}

/// Flood every core with High priority work until the PC stops responding,
/// and see whether the guard brings it back.
fn pc_hang() -> Checked {
    let name = job_name("hang");
    let log = log_path(&name);
    let _ = std::fs::remove_file(&log);
    let threads = (cores() * 2).to_string();
    // The burner stops by itself after 20 seconds, guard or no guard.
    let mut burner = Worker::own(&["burn", "20", &threads])?;
    let job = Job::create(Some(&name))?;
    job.assign(burner.child.as_handle())?;
    process::set_priority(burner.child.as_handle(), Priority::High)?;
    let pid = burner.child.id().to_string();
    let mut guard = Worker::own(&["guard", &name, &pid, &log.to_string_lossy(), "kill"])?;
    let stop = Arc::new(AtomicBool::new(false));
    heartbeat(&mut guard, stop);
    guard.expect("ready", ANSWER)?;

    process::set_priority(process::this_process(), Priority::High)?;
    let start = Instant::now();
    burner.send("go")?;
    while start.elapsed() < Duration::from_secs(25) && !guard_log(&log).contains("done:") {
        thread::sleep(Duration::from_millis(500));
    }
    let took = start.elapsed().as_secs_f64();
    let _ = burner.child.kill();
    process::set_priority(process::this_process(), Priority::Normal)?;

    let text = guard_log(&log);
    let _ = std::fs::remove_file(&log);
    let seen = text.contains("PC hung");
    let how = text
        .lines()
        .find_map(|l| l.split_once("done: ").map(|(_, h)| h.to_owned()));
    Ok(match how {
        Some(how) if seen && how.starts_with("recovered") => (
            Outcome::Pass,
            format!("hang seen, {how}, {took:.0} s in all"),
        ),
        Some(how) if seen => (Outcome::Fail, format!("hang seen, {how}")),
        _ => (
            Outcome::Fail,
            format!("no hang seen: {}", text.replace('\n', "; ")),
        ),
    })
}

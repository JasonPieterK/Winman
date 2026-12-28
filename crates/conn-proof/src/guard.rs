//! The hang guard: a small separate program that lets go when things stop.
//!
//! It holds its own handle to the job, so it can lift the limits even after
//! the program that set them is gone.

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, Write};
use std::os::windows::io::AsHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use conn_power::hang::{CanaryWatch, HEALTHY_TICKS, HEARTBEAT_LIMIT};
use conn_power::job::Job;
use conn_power::process::{self, Priority};
use conn_power::restore::RestoreList;

use crate::worker::Worker;

const LIFETIME: Duration = Duration::from_secs(90);

struct Log {
    file: File,
    start: Instant,
}

impl Log {
    fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self {
            file,
            start: Instant::now(),
        })
    }

    fn line(&mut self, text: &str) {
        let at = self.start.elapsed().as_secs_f64();
        let _ = writeln!(self.file, "{at:.1} {text}");
        let _ = self.file.flush();
    }
}

struct Heartbeat {
    last: Mutex<Instant>,
    closed: AtomicBool,
}

/// Arguments: job name, program to watch, log file, `kill` or `keep`.
pub fn run(args: &[&str]) -> io::Result<()> {
    let [name, pid, log_path, last_step] = args else {
        return Err(io::Error::other("guard needs four arguments"));
    };
    let pid: u32 = pid
        .parse()
        .map_err(|_| io::Error::other("bad process id"))?;
    let may_end_app = *last_step == "kill";
    let job = Job::open(name).map_err(io::Error::other)?;
    let target = process::open_own(pid).map_err(io::Error::other)?;
    let mut log = Log::open(Path::new(log_path))?;

    process::set_priority(process::this_process(), Priority::High).map_err(io::Error::other)?;
    let _ = process::raise_this_thread();

    let beat = Arc::new(Heartbeat {
        last: Mutex::new(Instant::now()),
        closed: AtomicBool::new(false),
    });
    let reader = Arc::clone(&beat);
    thread::spawn(move || {
        let _ = process::raise_this_thread();
        for line in io::stdin().lock().lines() {
            if line.is_err() {
                break;
            }
            *reader.last.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
        }
        reader.closed.store(true, Ordering::SeqCst);
    });

    let canary = Worker::own(&["canary"])?;
    process::set_priority(canary.child.as_handle(), Priority::Normal).map_err(io::Error::other)?;

    let mut watch = CanaryWatch::default();
    let mut second = Instant::now();
    let mut ready = false;
    let started = Instant::now();
    let hung = loop {
        thread::sleep(Duration::from_millis(100));
        if beat.closed.load(Ordering::SeqCst) {
            log.line("seen: Conn closed");
            break false;
        }
        let silent = beat
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed();
        if silent > HEARTBEAT_LIMIT {
            log.line("seen: Conn stopped responding");
            break false;
        }
        if started.elapsed() > LIFETIME {
            log.line("seen: time limit");
            break false;
        }
        if second.elapsed() >= Duration::from_secs(1) {
            second = Instant::now();
            let ticks = u32::try_from(canary.drain()).unwrap_or(u32::MAX);
            if !ready && ticks >= HEALTHY_TICKS {
                ready = true;
                println!("ready");
            }
            if watch.second(ticks) {
                log.line(&format!("seen: PC hung ({ticks} of 10 ticks)"));
                break true;
            }
        }
    };

    // Let go in order, mildest step first.
    for problem in job.release_all() {
        log.line(&format!("could not lift {problem}"));
    }
    log.line("step 1: limits lifted");
    for problem in RestoreList::default_location().restore_all() {
        log.line(&format!("could not restore {problem}"));
    }
    log.line("step 2: saved settings restored");
    match process::set_priority(target.as_handle(), Priority::Normal) {
        Ok(()) => log.line("step 3: app back to normal priority"),
        Err(e) => log.line(&format!("step 3 failed: {}", e.message())),
    }
    if !hung {
        log.line("done: released");
        return Ok(());
    }
    canary.drain();
    if recovers(&canary, Duration::from_secs(4)) {
        log.line("done: recovered by normal priority");
        return Ok(());
    }
    if may_end_app {
        match job.terminate() {
            Ok(()) => log.line("step 4: app ended"),
            Err(e) => log.line(&format!("step 4 failed: {}", e.message())),
        }
        if recovers(&canary, Duration::from_secs(4)) {
            log.line("done: recovered by ending the app");
            return Ok(());
        }
    }
    log.line("done: still stuck");
    Ok(())
}

fn recovers(canary: &Worker, within: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < within {
        thread::sleep(Duration::from_secs(1));
        if canary.drain() >= HEALTHY_TICKS as usize {
            return true;
        }
    }
    false
}

/// Where the guard of one test writes what it did.
pub fn log_path(job_name: &str) -> PathBuf {
    let file: String = job_name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    std::env::temp_dir().join(format!("{file}.log"))
}

/// Send a heartbeat to a guard twice a second until `stop` is set.
pub fn heartbeat(guard: &mut Worker, stop: Arc<AtomicBool>) {
    let Some(mut pipe) = guard.take_stdin() else {
        return;
    };
    thread::spawn(move || {
        loop {
            // The pipe stays open while stopped, so this looks like a freeze.
            if !stop.load(Ordering::SeqCst) && writeln!(pipe, "beat").is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(500));
        }
    });
}

/// Stands in for Conn: caps a program, starts a guard, then gets killed or
/// frozen by the test. Argument: job name.
pub fn controller(args: &[&str]) -> io::Result<()> {
    let [name] = args else {
        return Err(io::Error::other("controller needs a job name"));
    };
    let cores = thread::available_parallelism()?.get().to_string();
    let job = Job::create(Some(name)).map_err(io::Error::other)?;
    let mut burner = Worker::own(&["burn", "30", &cores])?;
    job.assign(burner.child.as_handle())
        .map_err(io::Error::other)?;
    job.cpu_cap(Some(10)).map_err(io::Error::other)?;
    burner.send("go")?;

    let pid = burner.child.id().to_string();
    let log = log_path(name);
    let mut guard = Worker::own(&["guard", name, &pid, &log.to_string_lossy(), "keep"])?;
    let frozen = Arc::new(AtomicBool::new(false));
    heartbeat(&mut guard, Arc::clone(&frozen));
    guard.expect("ready", Duration::from_secs(15))?;
    println!("burner {pid}");

    for line in io::stdin().lock().lines() {
        if line?.trim() == "freeze" {
            frozen.store(true, Ordering::SeqCst);
        }
    }
    Ok(())
}

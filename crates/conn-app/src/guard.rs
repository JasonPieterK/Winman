//! The hang guard: a second copy of Conn that only knows how to let go.
//!
//! It runs at high priority, keeps its own handles to the shared limits, and
//! puts everything back if Conn closes, stops answering, the PC starves or you
//! press Ctrl+Alt+0.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use conn_core::journal::Journal;
use conn_core::win::engine;
use conn_power::hang::{CanaryWatch, HEARTBEAT_LIMIT};
use conn_power::job::Job;
use conn_power::process::{self, Priority};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

const NO_WINDOW: u32 = 0x0800_0000;
const NORMAL_CLASS: u32 = 0x0000_0020;
const LOW_MEMORY: u64 = 256 * 1024 * 1024;

/// Conn's end of the guard.
pub struct Link {
    child: Child,
    pipe: ChildStdin,
}

impl Link {
    pub fn start(journal: &Path, events: Sender<crate::worker::Command>) -> Option<Self> {
        let mut child = Command::new(std::env::current_exe().ok()?)
            .arg("--guard")
            .arg(journal)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .creation_flags(NO_WINDOW)
            .spawn()
            .ok()?;
        let pipe = child.stdin.take()?;
        let out = child.stdout.take()?;
        thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if let Some(why) = line.strip_prefix("released\t") {
                    let _ = events.send(crate::worker::Command::Released(why.to_owned()));
                }
            }
        });
        Some(Self { child, pipe })
    }

    /// Off: the guard no longer lets go by itself. Ctrl+Alt+0 and putting
    /// things back when Conn closes or crashes stay.
    pub fn arm(&mut self, on: bool) {
        let word = if on { "on" } else { "off" };
        let _ = writeln!(self.pipe, "{word}").and_then(|()| self.pipe.flush());
    }

    /// Whether a hang or full memory also ends the programs under a limit.
    pub fn end_apps(&mut self, on: bool) {
        let word = if on { "end" } else { "keep" };
        let _ = writeln!(self.pipe, "{word}").and_then(|()| self.pipe.flush());
    }

    pub fn beat(&mut self) {
        // A guard that has gone is noticed at the next start of Conn.
        let _ = writeln!(self.pipe, "b").and_then(|()| self.pipe.flush());
        let _ = self.child.try_wait();
    }
}

struct Signals {
    last_beat: Mutex<Option<Instant>>,
    closed: AtomicBool,
    hotkey: AtomicBool,
    ticks: AtomicU32,
    off: AtomicBool,
    ends: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The guard program itself. Returns when Conn is gone.
pub fn run(journal: PathBuf) {
    let _ = process::set_priority(process::this_process(), Priority::High);
    let _ = process::raise_this_thread();

    let signals = Arc::new(Signals {
        last_beat: Mutex::new(None),
        closed: AtomicBool::new(false),
        hotkey: AtomicBool::new(false),
        ticks: AtomicU32::new(0),
        off: AtomicBool::new(false),
        ends: AtomicBool::new(false),
    });

    let s = signals.clone();
    thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            match line.as_str() {
                "off" => s.off.store(true, Ordering::Release),
                "on" => s.off.store(false, Ordering::Release),
                "end" => s.ends.store(true, Ordering::Release),
                "keep" => s.ends.store(false, Ordering::Release),
                _ => {}
            }
            *lock(&s.last_beat) = Some(Instant::now());
        }
        s.closed.store(true, Ordering::Release);
    });
    // A second program at normal priority: if it gets no time, nothing
    // ordinary does. It ends when the guard's end of its pipe closes.
    let canary = std::env::current_exe().and_then(|exe| {
        Command::new(exe)
            .arg("--canary")
            .stdout(Stdio::piped())
            .creation_flags(NO_WINDOW | NORMAL_CLASS)
            .spawn()
    });
    if let Ok(mut child) = canary
        && let Some(out) = child.stdout.take()
    {
        let s = signals.clone();
        thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                if line.is_err() {
                    break;
                }
                s.ticks.fetch_add(1, Ordering::Relaxed);
            }
        });
    }
    let s = signals.clone();
    thread::spawn(move || watch_hotkey(&s.hotkey));

    let mut jobs: HashMap<String, Job> = HashMap::new();
    let mut canary = CanaryWatch::default();
    let mut low_seconds = 0;
    let mut second = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(200));
        let current = Journal::load(&journal).unwrap_or_default();
        // Hold each shared limit open, so it can be lifted even if Conn dies.
        for name in &current.jobs {
            if !jobs.contains_key(name)
                && let Ok(job) = Job::open(name)
            {
                jobs.insert(name.clone(), job);
            }
        }

        let closed = signals.closed.load(Ordering::Acquire);
        let mut why = None;
        if signals.hotkey.swap(false, Ordering::AcqRel) {
            why = Some("You pressed Ctrl+Alt+0.");
        }
        let silent = lock(&signals.last_beat).is_some_and(|at| at.elapsed() > HEARTBEAT_LIMIT);
        if silent {
            why = Some("Conn stopped answering.");
        }
        if second.elapsed() >= Duration::from_secs(1) {
            second = Instant::now();
            if canary.second(signals.ticks.swap(0, Ordering::Relaxed)) {
                why = Some("The PC stopped responding.");
            }
            let (free, _) = process::free_memory();
            low_seconds = if free > 0 && free < LOW_MEMORY {
                low_seconds + 1
            } else {
                0
            };
            if low_seconds >= 3 {
                why = Some("Memory ran out.");
            }
        }

        // Switched off, only the keys you press still let go.
        if signals.off.load(Ordering::Acquire) && why != Some("You pressed Ctrl+Alt+0.") {
            why = None;
            low_seconds = 0;
        }

        if (closed || why.is_some()) && (!current.is_empty() || engine::has_saved_caps()) {
            engine::restore_from(&current, &jobs);
            // Only when asked for, and only for trouble the PC is in: the
            // programs that were limited are the ones that caused it.
            if signals.ends.load(Ordering::Acquire)
                && matches!(why, Some("The PC stopped responding." | "Memory ran out."))
            {
                for program in &current.programs {
                    let _ = engine::end(program.pid);
                }
            }
            let _ = Journal::default().save(&journal);
            jobs.clear();
            if let Some(why) = why {
                let mut out = io::stdout().lock();
                let _ = writeln!(out, "released\t{why}").and_then(|()| out.flush());
            }
        }
        if silent {
            // Wait for Conn to answer again before judging it a second time.
            *lock(&signals.last_beat) = None;
        }
        if closed {
            return;
        }
    }
}

/// Ten ticks a second for as long as the guard listens.
pub fn canary() {
    let mut out = io::stdout().lock();
    while writeln!(out, "t").and_then(|()| out.flush()).is_ok() {
        thread::sleep(Duration::from_millis(100));
    }
}

fn watch_hotkey(pressed: &AtomicBool) {
    // SAFETY: registers a hotkey for this thread's own message queue.
    let ok = unsafe {
        RegisterHotKey(
            None,
            1,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            u32::from(b'0'),
        )
    };
    if ok.is_err() {
        return;
    }
    let mut message = MSG::default();
    // SAFETY: `message` is a valid output.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        if message.message == WM_HOTKEY {
            pressed.store(true, Ordering::Release);
        }
    }
}

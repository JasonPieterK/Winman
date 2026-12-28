//! The test programs that get limited, and how the test talks to them.
//!
//! A worker waits for a line before it does anything, so the limits are in
//! place first. Every worker ends by itself, even if the test dies.

use std::hint::black_box;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// A running copy of this program in one of its worker roles.
pub struct Worker {
    pub child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl Worker {
    pub fn spawn(exe: &Path, args: &[&str]) -> io::Result<Self> {
        let mut child = Command::new(exe)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("no pipe"))?;
        let (send, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            lines,
        })
    }

    /// Start a copy of the running program.
    pub fn own(args: &[&str]) -> io::Result<Self> {
        Self::spawn(&std::env::current_exe()?, args)
    }

    pub fn send(&mut self, line: &str) -> io::Result<()> {
        let pipe = self
            .stdin
            .as_mut()
            .ok_or_else(|| io::Error::other("pipe closed"))?;
        writeln!(pipe, "{line}")?;
        pipe.flush()
    }

    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.stdin.take()
    }

    /// The next line, without its first word, which must be `word`.
    pub fn expect(&self, word: &str, wait: Duration) -> io::Result<String> {
        let line = self
            .lines
            .recv_timeout(wait)
            .map_err(|_| io::Error::other(format!("test program did not answer '{word}'")))?;
        match line.split_once(' ') {
            Some((first, rest)) if first == word => Ok(rest.to_owned()),
            None if line == word => Ok(String::new()),
            _ => Err(io::Error::other(line)),
        }
    }

    /// Lines that arrived since the last call.
    pub fn drain(&self) -> usize {
        self.lines.try_iter().count()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn number(args: &[&str], at: usize) -> io::Result<u64> {
    args.get(at)
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| io::Error::other("missing number"))
}

/// Use all the CPU that is allowed, for a fixed time.
pub fn burn(args: &[&str]) -> io::Result<()> {
    let seconds = number(args, 0)?.min(60);
    let threads = number(args, 1)?.min(512);
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    if line.trim() != "go" {
        return Ok(());
    }
    let end = Instant::now() + Duration::from_secs(seconds);
    let spin = move || {
        let mut x = 0u64;
        while Instant::now() < end {
            for i in 0..10_000u64 {
                x = black_box(x.wrapping_mul(31).wrapping_add(i));
            }
        }
    };
    let workers: Vec<_> = (0..threads).map(|_| thread::spawn(spin)).collect();
    for w in workers {
        let _ = w.join();
    }
    Ok(())
}

/// A light, ordinary program: ten small jobs a second. The hang guard watches it.
pub fn canary() -> io::Result<()> {
    let end = Instant::now() + Duration::from_secs(120);
    let mut out = io::stdout();
    while Instant::now() < end {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(5) {
            black_box(0u64);
        }
        writeln!(out, "tick")?;
        thread::sleep(Duration::from_millis(100).saturating_sub(start.elapsed()));
    }
    Ok(())
}

/// Allocate memory when told, and report whether Windows allowed it.
pub fn memory() -> io::Result<()> {
    let mut held: Vec<Vec<u8>> = Vec::new();
    let mut out = io::stdout();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut words = line.split(' ');
        let command = words.next().unwrap_or_default();
        let megabytes: usize = words.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let answer = match command {
            // `alloc` gives the memory back at once, `touch` keeps it.
            "alloc" | "touch" => match filled(megabytes.min(2048)) {
                Some(block) => {
                    if command == "touch" {
                        held.push(block);
                    } else {
                        black_box(&block);
                    }
                    "ok"
                }
                None => "fail",
            },
            "walk" => {
                for block in &mut held {
                    for byte in block.iter_mut().step_by(4096) {
                        *byte = byte.wrapping_add(1);
                    }
                }
                black_box(&held);
                "ok"
            }
            _ => break,
        };
        writeln!(out, "{answer}")?;
    }
    Ok(())
}

fn filled(megabytes: usize) -> Option<Vec<u8>> {
    let bytes = megabytes * 1024 * 1024;
    let mut block = Vec::new();
    block.try_reserve_exact(bytes).ok()?;
    block.resize(bytes, 1u8);
    Some(block)
}

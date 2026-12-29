//! Fill the RAM, as a heavy game or too many browser tabs would, and see which
//! programs Windows takes memory from.

use std::os::windows::io::AsHandle;
use std::time::{Duration, Instant};

use conn_power::process;

use crate::report::{Outcome, Report};
use crate::verdict::{self, Left};
use crate::worker::Worker;

const MIB: usize = 1024 * 1024;
const HELD: usize = 256;
const CHUNK: u64 = 512 * 1024 * 1024;
/// Ask for up to this much more than is free, so Windows must take it from
/// someone.
const BEYOND_FREE: u64 = 8 * 1024 * 1024 * 1024;
/// Always leave Windows this much room to promise to other programs.
const SPARE_PROMISE: u64 = 4 * 1024 * 1024 * 1024;
const LONGEST: Duration = Duration::from_secs(60);
const KEEP: &str = "RAM keep loaded";
const FIRST: &str = "RAM low priority others";

fn holder() -> Result<Worker, Box<dyn std::error::Error>> {
    Ok(Worker::own(&["mem"])?)
}

fn touch(program: &mut Worker, megabytes: usize) -> Result<bool, Box<dyn std::error::Error>> {
    program.send(&format!("touch {megabytes}"))?;
    match program.expect("ok", Duration::from_secs(60)) {
        Ok(_) => Ok(true),
        Err(e) if e.to_string() == "fail" => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn loaded(program: &Worker) -> usize {
    process::loaded_memory(program.child.as_handle()).map_or(0, |b| b / MIB)
}

struct Measured {
    protected: Left,
    plain: Left,
    low: Left,
    filled_gb: f64,
    stopped: &'static str,
}

/// Read all of a program's memory again, as switching back to it would.
fn come_back(program: &mut Worker, megabytes: usize) -> Result<Left, Box<dyn std::error::Error>> {
    let start = Instant::now();
    program.send("walk")?;
    program.expect("ok", Duration::from_secs(60))?;
    Ok(Left {
        megabytes,
        millis: start.elapsed().as_millis(),
    })
}

fn measure() -> Result<Measured, Box<dyn std::error::Error>> {
    process::enable_working_set_privilege()?;
    // One with a guaranteed minimum, one ordinary, one marked to give way.
    let mut protected = holder()?;
    let mut plain = holder()?;
    let mut low = holder()?;
    process::give_up_memory_first(low.child.as_handle(), true)?;
    for p in [&mut protected, &mut plain, &mut low] {
        touch(p, HELD)?;
    }
    process::keep_loaded(protected.child.as_handle(), 128 * MIB)?;
    protected.send("walk")?;
    protected.expect("ok", Duration::from_secs(20))?;

    let (free, promise) = process::free_memory();
    let goal = (free + BEYOND_FREE).min(promise.saturating_sub(SPARE_PROMISE));
    let mut hog = holder()?;
    let mut filled = 0;
    let start = Instant::now();
    // Stop as soon as the ordinary program has lost most of its memory.
    let stopped = loop {
        if loaded(&plain) <= HELD / 4 {
            break "the ordinary app was pushed out";
        }
        if filled >= goal {
            break "no more memory to ask for";
        }
        if start.elapsed() >= LONGEST {
            break "time limit";
        }
        if !touch(&mut hog, (CHUNK / MIB as u64) as usize)? {
            break "Windows refused more";
        }
        filled += CHUNK;
    };
    let held = [loaded(&protected), loaded(&plain), loaded(&low)];
    // Give the RAM back, then see how fast each one is usable again.
    drop(hog);
    let measured = Measured {
        protected: come_back(&mut protected, held[0])?,
        plain: come_back(&mut plain, held[1])?,
        low: come_back(&mut low, held[2])?,
        filled_gb: filled as f64 / 1e9,
        stopped,
    };
    let _ = process::release_loaded_memory(protected.child.as_handle());
    Ok(measured)
}

fn describe(left: Left) -> String {
    format!("{} MB, back in {} ms", left.megabytes, left.millis)
}

pub fn run(report: &mut Report) {
    println!("... testing: RAM under pressure (filling RAM, up to a minute)");
    match measure() {
        Ok(m) => {
            report.note(format!(
                "RAM filled with {:.0} GB, stopped: {}",
                m.filled_gb, m.stopped
            ));
            report.result(
                KEEP,
                verdict::kept_loaded(m.protected, m.plain),
                &format!(
                    "128 MB minimum {}; ordinary {}",
                    describe(m.protected),
                    describe(m.plain)
                ),
            );
            report.result(
                FIRST,
                verdict::gave_up_first(m.low, m.plain),
                &format!(
                    "low priority {}; ordinary {}",
                    describe(m.low),
                    describe(m.plain)
                ),
            );
        }
        Err(e) => {
            report.result(KEEP, Outcome::Fail, &e.to_string());
            report.result(FIRST, Outcome::Fail, &e.to_string());
        }
    }
}

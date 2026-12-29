//! Fill the RAM, as a heavy game or too many browser tabs would, and see which
//! programs Windows takes memory from.

use std::os::windows::io::AsHandle;
use std::time::{Duration, Instant};

use conn_power::process;

use crate::report::{Outcome, Report};
use crate::verdict;
use crate::worker::Worker;

const MIB: usize = 1024 * 1024;
const HELD: usize = 256;
const CHUNK: u64 = 512 * 1024 * 1024;
/// Ask for this much more than is free, so Windows must take it from someone.
const BEYOND_FREE: u64 = 4 * 1024 * 1024 * 1024;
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
    protected: usize,
    plain: usize,
    low: usize,
    filled_gb: f64,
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
    // Stop as soon as the ordinary program has lost half: that is proof enough.
    while filled < goal && start.elapsed() < LONGEST && loaded(&plain) > HELD / 2 {
        if !touch(&mut hog, (CHUNK / MIB as u64) as usize)? {
            break;
        }
        filled += CHUNK;
    }
    let measured = Measured {
        protected: loaded(&protected),
        plain: loaded(&plain),
        low: loaded(&low),
        filled_gb: filled as f64 / 1e9,
    };
    let _ = process::release_loaded_memory(protected.child.as_handle());
    Ok(measured)
}

pub fn run(report: &mut Report) {
    println!("... testing: RAM under pressure (filling RAM, up to a minute)");
    match measure() {
        Ok(m) => {
            let filled = format!("after filling {:.0} GB", m.filled_gb);
            let keep = verdict::kept_loaded(HELD, m.protected, m.plain);
            report.result(
                KEEP,
                keep,
                &format!(
                    "{filled}: app with 128 MB minimum holds {} MB, ordinary app {} MB",
                    m.protected, m.plain
                ),
            );
            report.result(
                FIRST,
                verdict::gave_up_first(HELD, m.low, m.plain),
                &format!(
                    "{filled}: low priority app holds {} MB, ordinary app {} MB",
                    m.low, m.plain
                ),
            );
        }
        Err(e) => {
            report.result(KEEP, Outcome::Fail, &e.to_string());
            report.result(FIRST, Outcome::Fail, &e.to_string());
        }
    }
}

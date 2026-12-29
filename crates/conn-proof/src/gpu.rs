//! Ways to hand the GPU to one program, each measured on two copies of the
//! same renderer.

use std::io;
use std::os::windows::io::AsHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use conn_power::nvapi::{self, NvError};
use conn_power::process::{self, Priority};
use conn_power::restore::{Entry, RestoreList};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

use crate::report::{Outcome, Report};
use crate::suite::{Checked, check};
use crate::verdict::{self, share};
use crate::worker::Worker;

/// Draw with Microsoft's software adapter. For CI, which has no GPU: it shows
/// that the GPU checks run, not that the controls work.
pub static SOFTWARE: AtomicBool = AtomicBool::new(false);

const ANSWER: Duration = Duration::from_secs(20);
const PROFILE: &str = "Conn proof test";
/// A copy of this program with its own name, so a driver setting can hit one
/// renderer and not the other.
const TARGET: &str = "conn-frametarget.exe";

/// `x` is where its window opens. A `front` window may take the keyboard.
fn renderer(exe: &Path, x: u32, front: bool) -> io::Result<(Worker, String)> {
    let x = x.to_string();
    let mut args = vec!["render", x.as_str()];
    if front {
        args.push("front");
    }
    if SOFTWARE.load(Ordering::Relaxed) {
        args.push("warp");
    }
    let program = Worker::spawn(exe, &args)?;
    let name = program.expect("ready", ANSWER)?;
    Ok((program, name))
}

fn target_copy() -> io::Result<PathBuf> {
    let target = std::env::temp_dir().join(TARGET);
    std::fs::copy(std::env::current_exe()?, &target)?;
    Ok(target)
}

fn load(program: &mut Worker, steps: u32) -> io::Result<()> {
    program.send(&format!("load {steps}"))?;
    program.expect("ok", ANSWER).map(drop)
}

fn fps(program: &Worker) -> io::Result<f64> {
    let value = program.expect("fps", Duration::from_secs(40))?;
    value
        .parse()
        .map_err(|_| io::Error::other("bad frame rate"))
}

fn alone(program: &mut Worker, seconds: u32) -> io::Result<f64> {
    program.send(&format!("go {seconds}"))?;
    fps(program)
}

fn both(first: &mut Worker, second: &mut Worker) -> io::Result<(f64, f64)> {
    first.send("go 5")?;
    second.send("go 5")?;
    Ok((fps(first)?, fps(second)?))
}

/// Work per pixel that lets one renderer draw about 60 frames a second.
fn calibrate(program: &mut Worker) -> io::Result<u32> {
    let mut steps = 200;
    for _ in 0..2 {
        load(program, steps)?;
        let rate = alone(program, 2)?;
        steps = (f64::from(steps) * rate / 60.0).clamp(10.0, 20_000.0) as u32;
    }
    Ok(steps)
}

/// Rank `high` above `low`. Returns whether Windows allowed High.
fn rank(high: &Worker, low: &Worker) -> Result<bool, Box<dyn std::error::Error>> {
    process::set_gpu_priority(low.child.as_handle(), Priority::Idle)?;
    let allowed = process::set_gpu_priority(high.child.as_handle(), Priority::High).is_ok();
    if !allowed {
        process::set_gpu_priority(high.child.as_handle(), Priority::Normal)?;
    }
    if !process::gpu_priority_is(low.child.as_handle(), Priority::Idle) {
        return Err("Windows did not keep the setting".into());
    }
    Ok(allowed)
}

fn normal(programs: [&Worker; 2]) -> Result<(), Box<dyn std::error::Error>> {
    for p in programs {
        process::set_gpu_priority(p.child.as_handle(), Priority::Normal)?;
        if !process::gpu_priority_is(p.child.as_handle(), Priority::Normal) {
            return Err("priority was not restored".into());
        }
    }
    Ok(())
}

fn points(change: f64) -> String {
    format!("{:+.0}", change * 100.0)
}

/// Run every GPU check. `ask_click` is false on CI, where nobody can click.
pub fn run(report: &mut Report, list: &RestoreList, ask_click: bool) {
    let found = std::env::current_exe()
        .and_then(|exe| renderer(&exe, 40, false))
        .map(|(_, name)| name);
    let name = match found {
        Ok(name) => name,
        Err(e) => {
            report.result("GPU checks", Outcome::Skipped, &format!("no GPU: {e}"));
            return;
        }
    };
    report.note(format!("GPU: {name}"));
    check(report, "GPU priority, side by side", side_by_side);
    front_and_behind(report, ask_click);
    check(report, "GPU: pause the other app", pause_other);
    check(report, "GPU: cap the other app", || cap_other(list));
    check(report, "Frame cap (NVIDIA)", || frame_cap(list));
}

/// Two renderers, neither in front, loaded alike.
fn pair() -> io::Result<(Worker, Worker, u32)> {
    let exe = std::env::current_exe()?;
    let (mut first, _) = renderer(&exe, 40, false)?;
    let steps = calibrate(&mut first)?;
    load(&mut first, steps)?;
    let (mut second, _) = renderer(&target_copy()?, 400, false)?;
    load(&mut second, steps)?;
    Ok((first, second, steps))
}

fn side_by_side() -> Checked {
    let (mut first, mut second, _) = pair()?;
    let even = both(&mut first, &mut second)?;
    let allowed = rank(&first, &second)?;
    let up_first = both(&mut first, &mut second)?;
    rank(&second, &first)?;
    let up_second = both(&mut first, &mut second)?;
    normal([&first, &second])?;

    let swing = verdict::swing(up_first, up_second);
    let outcome = if swing >= verdict::USEFUL_SWING {
        Outcome::Pass
    } else {
        Outcome::Dropped
    };
    let detail = format!(
        "fps equal {:.0}/{:.0}, first ranked {:.0}/{:.0}, second ranked {:.0}/{:.0}; \
         ranking moved {:.0} points of the frames{}",
        even.0,
        even.1,
        up_first.0,
        up_first.1,
        up_second.0,
        up_second.1,
        swing * 100.0,
        if allowed { "" } else { " (High refused)" }
    );
    Ok((outcome, detail))
}

/// The case that matters for a game: one app in front, one behind.
fn front_and_behind(report: &mut Report, ask_click: bool) {
    const BEHIND: &str = "GPU priority, app behind";
    const FRONT: &str = "GPU priority, app in front";
    println!("... testing: GPU priority with one app in front");
    match measure_front(ask_click) {
        Ok(Some(Front {
            alone,
            even,
            behind_up,
            front_up,
        })) => {
            let gain = share(behind_up.1, behind_up.0) - share(even.1, even.0);
            report.result(
                BEHIND,
                if gain >= verdict::USEFUL_SHARE {
                    Outcome::Pass
                } else {
                    Outcome::Dropped
                },
                &format!(
                    "behind app {:.0} fps, ranked higher {:.0} fps ({} points)",
                    even.1,
                    behind_up.1,
                    points(gain)
                ),
            );
            report.result(
                FRONT,
                verdict::hand_over(alone, even.0, front_up.0),
                &format!(
                    "front app: alone {alone:.0} fps, with another behind {:.0} fps, ranked \
                     higher {:.0} fps",
                    even.0, front_up.0
                ),
            );
        }
        Ok(None) => {
            let why = "Windows did not put the test window in front";
            report.result(BEHIND, Outcome::Skipped, why);
            report.result(FRONT, Outcome::Skipped, why);
        }
        Err(e) => {
            report.result(BEHIND, Outcome::Fail, &e.to_string());
            report.result(FRONT, Outcome::Fail, &e.to_string());
        }
    }
}

/// Ask the renderer to take the front for up to `seconds`.
fn in_front(program: &mut Worker, seconds: u32) -> io::Result<bool> {
    // SAFETY: only lets our own child take the foreground. It fails harmlessly
    // when this program does not have it.
    let _ = unsafe { AllowSetForegroundWindow(program.child.id()) };
    program.send(&format!("front {seconds}"))?;
    Ok(program.expect("front", ANSWER + Duration::from_secs(seconds.into()))? == "yes")
}

type Pair = (f64, f64);

/// Frame rates as (front, behind).
struct Front {
    /// The front app with nothing else drawing.
    alone: f64,
    even: Pair,
    behind_up: Pair,
    front_up: Pair,
}

fn measure_front(ask_click: bool) -> Result<Option<Front>, Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?;
    let (mut behind, _) = renderer(&target_copy()?, 400, false)?;
    let (mut front, _) = renderer(&exe, 40, true)?;
    let steps = calibrate(&mut front)?;
    load(&mut front, steps)?;
    load(&mut behind, steps)?;
    if !in_front(&mut front, 2)? {
        if !ask_click {
            return Ok(None);
        }
        println!("\x07>>> CLICK the LEFT small test window now (you have 30 seconds).");
        if !in_front(&mut front, 30)? {
            return Ok(None);
        }
    }
    let alone = alone(&mut front, 4)?;
    let even = both(&mut front, &mut behind)?;
    rank(&behind, &front)?;
    let behind_up = both(&mut front, &mut behind)?;
    rank(&front, &behind)?;
    let front_up = both(&mut front, &mut behind)?;
    normal([&front, &behind])?;
    Ok(Some(Front {
        alone,
        even,
        behind_up,
        front_up,
    }))
}

/// The app to hold back and the app chosen over it. Windows tends to favor the
/// one that started first, so the one held back goes first: that way there is
/// competition to win. `steps` is found on the first run and then kept.
fn contenders(steps: Option<u32>) -> io::Result<(Worker, Worker, u32)> {
    let (mut other, _) = renderer(&target_copy()?, 40, false)?;
    let steps = match steps {
        Some(s) => s,
        None => calibrate(&mut other)?,
    };
    load(&mut other, steps)?;
    let (mut chosen, _) = renderer(&std::env::current_exe()?, 400, false)?;
    load(&mut chosen, steps)?;
    Ok((other, chosen, steps))
}

fn pause_other() -> Checked {
    let (mut other, mut chosen, _) = contenders(None)?;
    let alone = alone(&mut chosen, 4)?;
    let (held, competing) = both(&mut other, &mut chosen)?;
    other.send("go 5")?;
    chosen.send("go 5")?;
    process::set_paused(other.child.as_handle(), true)?;
    let paused = fps(&chosen);
    process::set_paused(other.child.as_handle(), false)?;
    fps(&other)?;
    let paused = paused?;
    Ok((
        verdict::hand_over(alone, competing, paused),
        format!(
            "chosen app: alone {alone:.0} fps, competing {competing:.0} fps (other {held:.0}), \
             other paused {paused:.0} fps"
        ),
    ))
}

/// Save the change, set the cap. `Err` holds the report line if it cannot.
fn set_cap(list: &RestoreList, cap: u32) -> Result<Result<(), (Outcome, String)>, io::Error> {
    let entry = Entry::FrameCapProfile(PROFILE.to_owned());
    list.add(entry.clone())?;
    Ok(match nvapi::set_frame_cap(PROFILE, TARGET, cap) {
        Ok(()) => Ok(()),
        Err(NvError::NotAvailable) => {
            list.remove(&entry)?;
            let why = "no NVIDIA driver; AMD and Intel are not built";
            Err((Outcome::Skipped, why.into()))
        }
        Err(e) => {
            list.restore_all();
            let outcome = if e == NvError::NeedsAdmin {
                Outcome::Skipped
            } else {
                Outcome::Fail
            };
            Err((outcome, e.to_string()))
        }
    })
}

fn cap_other(list: &RestoreList) -> Checked {
    let (mut other, mut chosen, steps) = contenders(None)?;
    let alone = alone(&mut chosen, 4)?;
    let (held, competing) = both(&mut other, &mut chosen)?;
    drop((other, chosen));
    // Well under what the other app manages now, or the cap holds nothing back.
    let cap = (held / 3.0).clamp(5.0, 30.0) as u32;
    if let Err(line) = set_cap(list, cap)? {
        return Ok(line);
    }
    // The driver reads the cap when a program starts, so both start again, in
    // the same order.
    let capped = contenders(Some(steps))
        .and_then(|(mut other, mut chosen, _)| both(&mut other, &mut chosen));
    let problems = list.restore_all();
    if !problems.is_empty() {
        return Ok((Outcome::Fail, problems.join("; ")));
    }
    let (held_capped, helped) = capped?;
    Ok((
        verdict::hand_over(alone, competing, helped),
        format!(
            "chosen app: alone {alone:.0} fps, competing {competing:.0} fps (other {held:.0}), \
             other capped at {cap} (ran {held_capped:.0}) gave {helped:.0} fps"
        ),
    ))
}

fn uncapped_fps(exe: &Path) -> io::Result<f64> {
    let (mut program, _) = renderer(exe, 40, false)?;
    load(&mut program, 10)?;
    alone(&mut program, 4)
}

fn frame_cap(list: &RestoreList) -> Checked {
    let target = target_copy()?;
    let before = uncapped_fps(&target)?;
    if before <= 45.0 {
        let why = format!("already limited to {before:.0} fps, turn V-Sync off");
        return Ok((Outcome::Skipped, why));
    }
    if let Err(line) = set_cap(list, 30)? {
        return Ok(line);
    }
    let capped = uncapped_fps(&target);
    let problems = list.restore_all();
    if !problems.is_empty() {
        return Ok((Outcome::Fail, problems.join("; ")));
    }
    let capped = capped?;
    let after = uncapped_fps(&target)?;
    Ok((
        verdict::frame_cap(before, capped, after),
        format!("fps: before {before:.0}, cap 30 gave {capped:.0}, removed {after:.0}"),
    ))
}

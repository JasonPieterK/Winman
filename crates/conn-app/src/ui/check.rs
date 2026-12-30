//! Try a control inside a real game, twice over: GPU priority (the game's
//! share of the card as normal, then with every other app on Low), or all the
//! controls you set (the game's frames a second with them off, then on).
//!
//! The game itself is only touched if Conn may touch it, so a game with
//! anti-cheat is measured and left alone.

use super::widgets::Mirror as _;
use std::time::Instant;

use conn_core::frames::{Fps, Frames};
use conn_core::limits::{GPU_HIGH, GPU_LOW, GPU_NORMAL};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div, px};

use super::widgets::{Look, Press as _, button, strong, text};
use super::{Conn, OTHERS, Plan};

/// Seconds to switch to the game, then to measure each side.
const READY: u64 = 10;
const PHASE: u64 = 20;
/// Frames vary with the scene, so each side of that check is longer.
const FRAMES_PHASE: u64 = 30;
/// The first seconds of a side are not counted.
const SETTLE: u64 = 4;

#[derive(Clone, Copy, Default)]
struct Side {
    game: f32,
    card: f32,
    count: u32,
}

impl Side {
    fn mean(self) -> (f32, f32) {
        let n = self.count.max(1) as f32;
        (self.game / n, self.card / n)
    }
}

pub struct Check {
    key: String,
    name: String,
    started: Instant,
    before: Plan,
    phase: usize,
    sides: [Side; 2],
    /// Set for the frames check.
    watch: Option<Watch>,
}

/// The frames check's listener and what it has heard.
struct Watch {
    #[cfg(windows)]
    trace: conn_core::win::present::PresentTrace,
    seen: [Frames; 2],
    /// The game's processes, as seen while measuring.
    pids: std::collections::BTreeSet<u32>,
}

impl Watch {
    #[cfg(windows)]
    fn start() -> Result<Self, String> {
        Ok(Self {
            trace: conn_core::win::present::PresentTrace::start("ConnFrames")?,
            seen: Default::default(),
            pids: Default::default(),
        })
    }

    #[cfg(not(windows))]
    fn start() -> Result<Self, String> {
        Err("Frames are only counted on Windows".to_owned())
    }

    fn take(&self) -> Frames {
        #[cfg(windows)]
        return self.trace.take();
        #[cfg(not(windows))]
        Frames::default()
    }
}

/// What a finished check found.
pub enum Report {
    /// The game's share and the whole card, percent.
    Priority {
        name: String,
        normal: (f32, f32),
        low: (f32, f32),
    },
    Frames {
        name: String,
        off: Option<Fps>,
        on: Option<Fps>,
    },
}

fn priority_verdict(normal: (f32, f32), low: (f32, f32)) -> &'static str {
    if normal.1 < 90.0 {
        "The card was not full, so priority had little to give. Raise the game's graphics and try again."
    } else if low.0 >= normal.0 + 3.0 {
        "The game got more of the card. Priority helps here."
    } else {
        "The game did not get more of the card. Priority made no clear difference here."
    }
}

/// Small differences are the scene, not the controls.
fn frames_verdict(off: Option<Fps>, on: Option<Fps>) -> &'static str {
    let (Some(off), Some(on)) = (off, on) else {
        return "No frames were seen from the game. Keep it on screen and try again.";
    };
    if on.average <= off.average * 0.95 {
        "Your controls made it worse here."
    } else if on.average >= off.average * 1.05 {
        "Your controls helped: more frames."
    } else if on.low >= off.low * 1.10 {
        "Your controls helped: fewer slow frames."
    } else {
        "No clear difference. Try again in the same spot."
    }
}

/// 0 is getting ready, 1 and 2 are the two sides, 3 is done.
fn phase(seconds: u64, length: u64) -> usize {
    if seconds < READY {
        0
    } else {
        (1 + (seconds - READY) / length).min(3) as usize
    }
}

impl Check {
    fn length(&self) -> u64 {
        if self.watch.is_some() {
            FRAMES_PHASE
        } else {
            PHASE
        }
    }
}

impl Conn {
    pub(super) fn start_fps_check(&mut self, key: &str) {
        match Watch::start() {
            Ok(watch) => {
                self.begin_check(key, Some(watch));
                self.note("Frames check started");
            }
            Err(why) => {
                self.notice = Some(format!(
                    "{why}. The frames check needs Conn run as administrator."
                ));
            }
        }
    }

    pub(super) fn start_check(&mut self, key: &str) {
        self.begin_check(key, None);
        self.note("GPU priority check started");
    }

    fn begin_check(&mut self, key: &str, watch: Option<Watch>) {
        self.check_report = None;
        self.check = Some(Check {
            name: self.name_of(key),
            key: key.to_owned(),
            started: Instant::now(),
            before: self.plan(),
            phase: 0,
            sides: [Side::default(); 2],
            watch,
        });
    }

    /// Stop without putting anything back; ALL OFF already does that.
    pub(super) fn drop_check(&mut self) {
        self.check = None;
    }

    pub(super) fn stop_check(&mut self) {
        if let Some(check) = self.check.take() {
            self.set_plan(check.before);
            self.note("Check stopped");
        }
    }

    /// Move to the next side when its time comes.
    pub(super) fn run_check(&mut self) {
        let Some(check) = &self.check else {
            return;
        };
        let now = phase(check.started.elapsed().as_secs(), check.length());
        if now == check.phase {
            return;
        }
        if check.watch.is_some() {
            self.turn_fps_check(now);
            return;
        }
        let key = check.key.clone();
        let (mut wanted, chosen) = check.before.clone();
        if now == 3 {
            let Some(check) = self.check.take() else {
                return;
            };
            self.check_report = Some(Report::Priority {
                name: check.name,
                normal: check.sides[0].mean(),
                low: check.sides[1].mean(),
            });
            self.set_plan(check.before);
            self.note("GPU priority check finished");
            return;
        }
        let low = now == 2;
        let mut others = wanted.remove(OTHERS).unwrap_or_default();
        others.gpu = if low { GPU_LOW } else { GPU_NORMAL };
        if !others.is_neutral() {
            wanted.insert(OTHERS.to_owned(), others);
        }
        if self.app(&key).is_some_and(|a| !a.kind.locked()) {
            let mut own = wanted.remove(&key).unwrap_or_default();
            own.gpu = if low { GPU_HIGH } else { GPU_NORMAL };
            if !own.is_neutral() {
                wanted.insert(key.clone(), own);
            }
        }
        // The game is the chosen app, so the limits for all others skip it.
        let chosen = if low { vec![key] } else { chosen };
        self.set_plan((wanted, chosen));
        if let Some(check) = &mut self.check {
            check.phase = now;
        }
    }

    /// The frames check moves on: controls off, then on, then the figures.
    fn turn_fps_check(&mut self, now: usize) {
        if now == 3 {
            let Some(check) = self.check.take() else {
                return;
            };
            let Some(watch) = check.watch else {
                return;
            };
            let pids: Vec<u32> = watch.pids.into_iter().collect();
            self.check_report = Some(Report::Frames {
                name: check.name,
                off: watch.seen[0].of(&pids),
                on: watch.seen[1].of(&pids),
            });
            self.note("Frames check finished");
            return;
        }
        let Some(check) = &mut self.check else {
            return;
        };
        check.phase = now;
        if let Some(watch) = &check.watch {
            // What was heard before this moment belongs to neither side.
            watch.take();
        }
        let plan = if now == 1 {
            Plan::default()
        } else {
            check.before.clone()
        };
        self.set_plan(plan);
    }

    /// Add one reading to the side being measured.
    pub(super) fn measure_check(&mut self) {
        let Some(check) = &mut self.check else {
            return;
        };
        let seconds = check.started.elapsed().as_secs();
        let length = check.length();
        let side = phase(seconds, length);
        // Only once the side has been set up, and after it has settled.
        let settled =
            (1..=2).contains(&side) && side == check.phase && (seconds - READY) % length >= SETTLE;
        if let Some(watch) = &mut check.watch {
            let heard = watch.take();
            if settled {
                watch.seen[side - 1].append(heard);
                if let Some(app) = self.apps.iter().find(|a| a.key == check.key) {
                    watch.pids.extend(app.procs.iter().map(|p| p.pid));
                }
            }
            return;
        }
        if !(1..=2).contains(&side) || (seconds - READY) % length < SETTLE {
            return;
        }
        let game = self
            .apps
            .iter()
            .find(|a| a.key == check.key)
            .and_then(|a| a.gpu);
        if let (Some(game), Some(card)) = (game, self.reading.gpu) {
            let side = &mut check.sides[side - 1];
            side.game += game;
            side.card += card;
            side.count += 1;
        }
    }

    pub(super) fn check_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let check = self.check.as_ref()?;
        let seconds = check.started.elapsed().as_secs();
        let length = check.length();
        let words = match phase(seconds, length) {
            0 => format!(
                "Go to {} now. Measuring starts in {} s.",
                check.name,
                READY.saturating_sub(seconds)
            ),
            side => {
                let what = match (&check.watch, side) {
                    (Some(_), 1) => ", your controls are off",
                    (Some(_), _) => ", your controls are on",
                    (None, _) => "",
                };
                format!(
                    "Keep playing. Part {side} of 2{what}, {} s left.",
                    (READY + length * side as u64).saturating_sub(seconds)
                )
            }
        };
        Some(
            div()
                .flex_rtl()
                .flex_none()
                .items_center()
                .gap(px(12.))
                .h(px(52.))
                .px(px(18.))
                .rounded(px(18.))
                .border_1()
                .border_color(t.acc)
                .bg(t.well)
                .child(strong(words, 14., t.t1).flex_1())
                .child(
                    button(&t, "check-stop", "x", "Stop the check", Look::Quiet)
                        .h(px(34.))
                        .on_press(cx.listener(|this, _, _, cx| {
                            this.stop_check();
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    pub(super) fn check_sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let report = self.check_report.as_ref()?;
        let line = |label: &'static str, main: String, side: String| {
            div()
                .flex_rtl()
                .items_center()
                .h(px(38.))
                .border_t_1()
                .border_color(t.line)
                .child(text(label, 14., t.t2).flex_1())
                .child(strong(main, 14., t.t1).w(px(150.)))
                .child(text(side, 13., t.t3).w(px(120.)))
        };
        let (title, rows, verdict, hint) = match report {
            Report::Priority { name, normal, low } => {
                let share = |label, (game, card): (f32, f32)| {
                    line(
                        label,
                        format!("{game:.0}% of the card"),
                        format!("card {card:.0}% busy"),
                    )
                };
                (
                    format!("GPU priority in {name}"),
                    [
                        share("Everything normal", *normal),
                        share("Other apps set to Low", *low),
                    ],
                    priority_verdict(*normal, *low),
                    "Compare the game's own frame counter too: that is what you feel.",
                )
            }
            Report::Frames { name, off, on } => {
                let rate = |label, fps: Option<Fps>| match fps {
                    Some(f) => line(
                        label,
                        format!("{:.0} FPS", f.average),
                        format!("1% low {:.0}", f.low),
                    ),
                    None => line(label, "not seen".to_owned(), String::new()),
                };
                (
                    format!("Frames in {name}"),
                    [rate("Controls off", *off), rate("Controls on", *on)],
                    frames_verdict(*off, *on),
                    "Frame cap, graphics card and upload cap need an app restart, so they are not compared.",
                )
            }
        };
        let content = div()
            .flex_rtl()
            .flex_col()
            .gap(px(14.))
            .child(strong(title, 25., t.t1))
            .child(div().flex_rtl().flex_col().children(rows))
            .child(text(verdict, 14., t.t1))
            .child(text(hint, 12.5, t.t3))
            .child(div().flex_rtl().justify_end().child(
                button(&t, "check-done", "check", "Done", Look::Main).on_press(cx.listener(
                    |this, _, _, cx| {
                        this.check_report = None;
                        cx.notify();
                    },
                )),
            ));
        Some(self.sheet(t.acc, content, "check-sheet"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sides_follow_the_clock() {
        assert_eq!(phase(0, PHASE), 0);
        assert_eq!(phase(READY, PHASE), 1);
        assert_eq!(phase(READY + PHASE, PHASE), 2);
        assert_eq!(phase(READY + 2 * PHASE, PHASE), 3);
        assert_eq!(phase(900, PHASE), 3);
    }

    #[test]
    fn small_differences_are_not_called_help() {
        let fps = |average, low| Some(Fps { average, low });
        assert!(frames_verdict(fps(100.0, 60.0), fps(102.0, 61.0)).starts_with("No clear"));
        assert!(frames_verdict(fps(100.0, 60.0), fps(110.0, 60.0)).ends_with("more frames."));
        assert!(frames_verdict(fps(100.0, 60.0), fps(101.0, 80.0)).ends_with("slow frames."));
        assert!(frames_verdict(fps(100.0, 60.0), fps(90.0, 80.0)).contains("worse"));
        assert!(frames_verdict(None, fps(90.0, 80.0)).starts_with("No frames"));
    }
}

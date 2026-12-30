//! Try GPU priority inside a real game: measure the game's share of the card
//! with everything as normal, then with every other app set to Low.
//!
//! The game itself is only touched if Conn may touch it, so a game with
//! anti-cheat is measured and left alone.

use super::widgets::Mirror as _;
use std::time::Instant;

use conn_core::limits::{GPU_HIGH, GPU_LOW, GPU_NORMAL};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div, px};

use super::widgets::{Look, Press as _, button, strong, text};
use super::{Conn, OTHERS, Plan};

/// Seconds to switch to the game, then to measure each side.
const READY: u64 = 10;
const PHASE: u64 = 20;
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
}

/// What a finished check found: the game's share and the whole card, percent.
pub struct Report {
    pub name: String,
    pub normal: (f32, f32),
    pub low: (f32, f32),
}

impl Report {
    pub fn verdict(&self) -> &'static str {
        if self.normal.1 < 90.0 {
            "The card was not full, so priority had little to give. Raise the game's graphics and try again."
        } else if self.low.0 >= self.normal.0 + 3.0 {
            "The game got more of the card. Priority helps here."
        } else {
            "The game did not get more of the card. Priority made no clear difference here."
        }
    }
}

/// 0 is getting ready, 1 and 2 are the two sides, 3 is done.
fn phase(seconds: u64) -> usize {
    if seconds < READY {
        0
    } else {
        (1 + (seconds - READY) / PHASE).min(3) as usize
    }
}

impl Conn {
    pub(super) fn start_check(&mut self, key: &str) {
        self.check_report = None;
        self.check = Some(Check {
            name: self.name_of(key),
            key: key.to_owned(),
            started: Instant::now(),
            before: self.plan(),
            phase: 0,
            sides: [Side::default(); 2],
        });
        self.note("GPU priority check started");
    }

    /// Stop without putting anything back; ALL OFF already does that.
    pub(super) fn drop_check(&mut self) {
        self.check = None;
    }

    pub(super) fn stop_check(&mut self) {
        if let Some(check) = self.check.take() {
            self.set_plan(check.before);
            self.note("GPU priority check stopped");
        }
    }

    /// Move to the next side when its time comes.
    pub(super) fn run_check(&mut self) {
        let Some(check) = &self.check else {
            return;
        };
        let now = phase(check.started.elapsed().as_secs());
        if now == check.phase {
            return;
        }
        let key = check.key.clone();
        let (mut wanted, chosen) = check.before.clone();
        if now == 3 {
            let Some(check) = self.check.take() else {
                return;
            };
            self.check_report = Some(Report {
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

    /// Add one reading to the side being measured.
    pub(super) fn measure_check(&mut self) {
        let Some(check) = &mut self.check else {
            return;
        };
        let seconds = check.started.elapsed().as_secs();
        let side = phase(seconds);
        if !(1..=2).contains(&side) || (seconds - READY) % PHASE < SETTLE {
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
        let words = match phase(seconds) {
            0 => format!(
                "Go to {} now. Measuring starts in {} s.",
                check.name,
                READY.saturating_sub(seconds)
            ),
            side => format!(
                "Keep playing. Part {side} of 2, {} s left.",
                (READY + PHASE * side as u64).saturating_sub(seconds)
            ),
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
        let line = |label: &'static str, (game, card): (f32, f32)| {
            div()
                .flex_rtl()
                .items_center()
                .h(px(38.))
                .border_t_1()
                .border_color(t.line)
                .child(text(label, 14., t.t2).flex_1())
                .child(strong(format!("{game:.0}% of the card"), 14., t.t1).w(px(150.)))
                .child(text(format!("card {card:.0}% busy"), 13., t.t3).w(px(120.)))
        };
        let content = div()
            .flex_rtl()
            .flex_col()
            .gap(px(14.))
            .child(strong(
                format!("GPU priority in {}", report.name),
                25.,
                t.t1,
            ))
            .child(
                div()
                    .flex_rtl()
                    .flex_col()
                    .child(line("Everything normal", report.normal))
                    .child(line("Other apps set to Low", report.low)),
            )
            .child(text(report.verdict(), 14., t.t1))
            .child(text(
                "Compare the game's own frame counter too: that is what you feel.",
                12.5,
                t.t3,
            ))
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
        assert_eq!(phase(0), 0);
        assert_eq!(phase(READY), 1);
        assert_eq!(phase(READY + PHASE), 2);
        assert_eq!(phase(READY + 2 * PHASE), 3);
        assert_eq!(phase(900), 3);
    }
}

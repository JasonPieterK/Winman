//! What keeps the PC usable, and what happened so far.

use super::widgets::Mirror as _;
use conn_core::limits::{CPU_FLOOR, OTHERS_CPU_FLOOR, RAM_FLOOR};
use gpui::{AnyElement, Context, Div, IntoElement, ParentElement, Styled, div, prelude::*, px};

use super::widgets::{Look, Press as _, button, card, gigabytes, icon, strong, text, tile};
use super::{Conn, Dialog};
use crate::worker::Command;

impl Conn {
    pub(super) fn safety(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let title = |glyph: &'static str, words: &'static str| {
            div()
                .flex_rtl()
                .items_center()
                .gap(px(12.))
                .child(tile(glyph, 38., t.well, t.acct))
                .child(strong(words, 17., t.t1))
        };
        let line = |glyph: &'static str, what: &'static str, then: String| -> Div {
            div()
                .flex_rtl()
                .gap(px(10.))
                .py(px(9.))
                .border_t_1()
                .border_color(t.line)
                .child(icon(glyph, 16., t.acct))
                .child(strong(what, 13.5, t.t1).w(px(150.)).flex_none())
                .child(text(then, 13.5, t.t2).flex_1().min_w_0())
        };
        let panel = || card(&t).p(px(20.)).gap(px(10.)).min_w_0();

        let off = self.settings.guard_off;
        let guard = panel()
            .child(
                div()
                    .flex_rtl()
                    .items_center()
                    .justify_between()
                    .child(title("shield", "Hang guard"))
                    .child(
                        button(
                            &t,
                            "guard-switch",
                            if off { "shield" } else { "x" },
                            if off { "Turn on" } else { "Turn off" },
                            if off { Look::Main } else { Look::Quiet },
                        )
                        .h(px(36.))
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.ask_guard(off);
                            cx.notify();
                        })),
                    ),
            )
            .child({
                let ends = self.settings.guard_end;
                div()
                    .flex_rtl()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        text(
                            "Also end the limited apps when the PC hangs or runs out of memory. Unsaved work in them is lost.",
                            12.5,
                            t.t2,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(
                        button(
                            &t,
                            "guard-ends",
                            if ends { "check" } else { "x" },
                            if ends { "On" } else { "Off" },
                            if ends { Look::Danger } else { Look::Quiet },
                        )
                        .h(px(36.))
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.settings.guard_end = !ends;
                            this.send(Command::GuardEnds(!ends));
                            this.store_settings();
                            cx.notify();
                        })),
                    )
            })
            .when(off, |el| {
                el.child(text(
                    "Off. Nothing lets go by itself. Ctrl+Alt+0 and ALL OFF still work.",
                    13.5,
                    t.bad,
                ))
            })
            .child(text(
                "A second small program. It puts everything back when:",
                13.5,
                t.t2,
            ))
            .child(
                div()
                    .flex_rtl()
                    .flex_col()
                    .child(line(
                        "x_box",
                        "Conn closes",
                        "Or crashes, or is ended.".into(),
                    ))
                    .child(line(
                        "hourglass",
                        "Conn stops",
                        "It has not answered for 3 seconds.".into(),
                    ))
                    .child(line(
                        "cpu",
                        "The PC stops",
                        "A normal program gets no time for 2 seconds.".into(),
                    ))
                    .child(line(
                        "ram",
                        "Memory runs out",
                        "Under 256 MB free for 3 seconds.".into(),
                    ))
                    .child(line(
                        "power",
                        "You press",
                        "Ctrl+Alt+0, from any app.".into(),
                    )),
            )
            .child(text(
                "No program can act during a full freeze, blue screen or power cut. Hold the power button: limits are gone after a restart.",
                12.,
                t.t3,
            ));

        let floor = panel()
            .child(title("lock", "The floor under every control"))
            .child(
                div()
                    .flex_rtl()
                    .flex_col()
                    .child(line(
                        "shield",
                        "Never changed",
                        "Windows, antivirus, anti-cheat, protected games and Conn.".into(),
                    ))
                    .child(line(
                        "cpu",
                        "CPU",
                        format!(
                            "One app can go down to {CPU_FLOOR}%. Under \"All other apps\", none below {OTHERS_CPU_FLOOR}%."
                        ),
                    ))
                    .child(line(
                        "ram",
                        "Memory",
                        format!("No cap goes below {}.", gigabytes(RAM_FLOOR)),
                    ))
                    .child(line(
                        "gauge",
                        "No overclocking",
                        "No control raises clocks, voltage or power above default.".into(),
                    )),
            )
            .child(div().flex_rtl().child(
                button(&t, "safety-off", "power", "ALL OFF now", Look::Danger).on_press(
                    cx.listener(|this, _, _, cx| {
                        this.all_off();
                        cx.notify();
                    }),
                ),
            ));

        let events: Vec<Div> = self
            .log
            .iter()
            .take(12)
            .map(|(at, what)| {
                let ago = at.elapsed().as_secs();
                let ago = if ago < 60 {
                    format!("{ago} s ago")
                } else {
                    format!("{} min ago", ago / 60)
                };
                div()
                    .flex_rtl()
                    .gap(px(10.))
                    .py(px(7.))
                    .border_t_1()
                    .border_color(t.line)
                    .child(text(ago, 12.5, t.t3).w(px(72.)).flex_none())
                    .child(text(what.clone(), 13., t.t2).flex_1().min_w_0())
            })
            .collect();
        let history = panel()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(title("history", "What happened"))
            .child(if events.is_empty() {
                div().child(text(
                    "Nothing yet. Each control change and guard action shows here.",
                    13.5,
                    t.t3,
                ))
            } else {
                div().flex_rtl().flex_col().children(events)
            });

        let running = self.testing.is_some();
        let test = panel()
            .flex_none()
            .child(title("gauge", "Test my controls"))
            .child(text(
                "Starts its own loads, turns each control on them, measures what changed and puts \
                 everything back. Your apps are not limited.",
                13.,
                t.t2,
            ))
            .child(
                div().flex_rtl().child(
                    button(
                        &t,
                        "self-test",
                        "gauge",
                        if running {
                            "Testing..."
                        } else {
                            "Start the test"
                        },
                        Look::Main,
                    )
                    .on_press(cx.listener(move |this, _, _, cx| {
                        if !running {
                            this.dialog = Some(Dialog::SelfTest);
                            cx.notify();
                        }
                    })),
                ),
            );

        div()
            .id("safety")
            .flex_rtl()
            .flex_col()
            .size_full()
            .gap(px(14.))
            .overflow_y_scroll()
            .child(
                div()
                    .flex_rtl()
                    .flex_none()
                    .items_start()
                    .gap(px(14.))
                    .child(guard.flex_1())
                    .child(floor.flex_1()),
            )
            .child(test)
            .child(history)
            .into_any_element()
    }
}

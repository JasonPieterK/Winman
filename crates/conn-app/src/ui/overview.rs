//! Six live readings, one minute of the chosen one, and who has the power.

use gpui::{
    AnyElement, App, Bounds, Context, IntoElement, ParentElement, Pixels, Rgba, Styled, Window,
    canvas, div, fill, point, prelude::*, px, relative, size,
};

use super::theme::Theme;
use super::widgets::{Look, button, card, icon, net_rate, rate, spark, strong, text, tile};
use super::{Conn, HISTORY, Metric, Page};

struct Head {
    big: String,
    unit: String,
    known: bool,
}

impl Conn {
    fn head(&self, metric: Metric) -> Head {
        let r = &self.reading;
        let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
        let (big, unit, known) = match metric {
            Metric::Cpu => (format!("{:.0}", r.cpu), "%".to_owned(), true),
            Metric::Gpu => match r.gpu {
                Some(g) => (format!("{g:.0}"), "%".to_owned(), true),
                None => ("n/a".to_owned(), String::new(), false),
            },
            Metric::Ram => (
                format!("{:.1}", gb(r.ram)),
                format!("of {:.0} GB", gb(r.ram_total)),
                true,
            ),
            Metric::Vram => match (r.vram, r.vram_total) {
                (Some(used), Some(total)) => (
                    format!("{:.1}", gb(used)),
                    format!("of {:.0} GB", gb(total)),
                    true,
                ),
                _ => ("n/a".to_owned(), String::new(), false),
            },
            Metric::Disk => {
                let (v, u) = rate(r.disk);
                (v, u.to_owned(), true)
            }
            Metric::Net => {
                let (v, u) = net_rate(r.net);
                (v, u.to_owned(), true)
            }
        };
        Head { big, unit, known }
    }

    /// The history of one metric, each value 0..1 of its top.
    fn line(&self, metric: Metric) -> Vec<f32> {
        let m = metric as usize;
        let top = match metric {
            Metric::Cpu | Metric::Gpu => 100.0,
            Metric::Ram => self.reading.ram_total as f64,
            Metric::Vram => self.reading.vram_total.unwrap_or(0) as f64,
            // Rates have no top, so the busiest second sets it.
            Metric::Disk | Metric::Net => self
                .history
                .iter()
                .map(|p| p.total[m])
                .fold(1_000_000.0, f64::max),
        };
        self.history
            .iter()
            .map(|p| (p.total[m] / top.max(1.0)) as f32)
            .collect()
    }

    fn metric_card(&self, metric: Metric, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let head = self.head(metric);
        let on = metric == self.metric;
        let line = self.line(metric);
        let tail = line[line.len().saturating_sub(18)..].to_vec();
        card(&t)
            .id(("metric", metric as usize))
            .flex_1()
            .min_w_0()
            .h(px(148.))
            .p(px(14.))
            .gap(px(6.))
            .cursor_pointer()
            .when(on, |el| el.border_color(t.acc))
            .hover(|s| s.bg(Theme::alpha(t.t1, 0.09)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.metric = metric;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(strong(metric.name(), 13.5, t.t2))
                    .child(tile(
                        metric.icon(),
                        34.,
                        if on {
                            t.acc.into()
                        } else {
                            gpui::Hsla::from(t.well)
                        },
                        if on { t.accink } else { t.acct },
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(5.))
                    .child(strong(head.big, 30., t.t1))
                    .child(text(head.unit, 13., t.t3)),
            )
            .child(div().flex_1().min_h_0().map(|el| {
                if head.known {
                    el.child(spark(tail, t.c3, t.acc, 4))
                } else {
                    el.child(text("Not reported by Windows", 12., t.t3))
                }
            }))
            .into_any_element()
    }

    fn chart(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let metric = self.metric;
        let split = matches!(metric, Metric::Cpu | Metric::Gpu | Metric::Ram);
        let columns: Vec<[f32; 3]> = if split {
            self.history
                .iter()
                .map(|p| p.split[metric as usize])
                .collect()
        } else {
            self.line(metric).iter().map(|v| [0.0, *v, 0.0]).collect()
        };
        let progress = self.progress();
        let colors: [Rgba; 3] = [t.acc, t.c2, t.c3];
        let track = t.well;
        let plot = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                let step = bounds.size.width / HISTORY as f32;
                let empty = HISTORY.saturating_sub(columns.len());
                for i in 0..HISTORY {
                    let x = bounds.origin.x + step * i as f32;
                    let width = step - px(3.);
                    window.paint_quad(
                        fill(
                            Bounds::new(point(x, bounds.origin.y), size(width, bounds.size.height)),
                            track,
                        )
                        .corner_radii(px(5.)),
                    );
                    let Some(k) = i.checked_sub(empty) else {
                        continue;
                    };
                    // Each column eases from the value its neighbour held.
                    let from = columns[k.saturating_sub(1)];
                    let to = columns[k];
                    let mut floor = bounds.origin.y + bounds.size.height;
                    for part in 0..3 {
                        let value = from[part] + (to[part] - from[part]) * progress;
                        let height = bounds.size.height * value.clamp(0.0, 1.0);
                        if height < px(1.5) {
                            continue;
                        }
                        floor -= height;
                        window.paint_quad(
                            fill(
                                Bounds::new(point(x, floor), size(width, height - px(1.))),
                                colors[part],
                            )
                            .corner_radii(px(3.)),
                        );
                    }
                }
            },
        )
        .size_full();

        let mut legend = div().flex().items_center().gap(px(14.));
        if split {
            for (name, ink, label) in [
                ("star", t.acc, "Chosen apps"),
                ("app_all", t.c2, "Other apps"),
                ("window", t.c3, "Windows"),
                ("free", t.t3, "Free"),
            ] {
                legend = legend.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(icon(name, 14., ink))
                        .child(text(label, 13., t.t3)),
                );
            }
        }
        let marks = self.marks.iter().rev().take(3).filter_map(|(at, what)| {
            let age = (self.samples - at) as usize;
            (age < HISTORY).then(|| {
                let x = (HISTORY - 1 - age) as f32 / HISTORY as f32;
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(x))
                    .border_l_1()
                    .border_dashed()
                    .border_color(t.t1)
                    .child(
                        div()
                            .absolute()
                            .top(px(-2.))
                            .when(x < 0.7, |el| el.left(px(5.)))
                            .when(x >= 0.7, |el| el.right(px(5.)))
                            .px(px(8.))
                            .py(px(2.))
                            .rounded(px(10.))
                            .bg(t.pill)
                            .child(strong(what.clone(), 11.5, t.pill_ink).whitespace_nowrap()),
                    )
            })
        });
        let _ = cx;
        card(&t)
            .flex_1()
            .min_w_0()
            .h_full()
            .p(px(20.))
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon(metric.icon(), 18., t.acct))
                    .child(
                        strong(format!("{}, last 60 seconds", metric.name()), 17., t.t1).flex_1(),
                    )
                    .child(legend),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(plot)
                    .children(marks),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(text("60 s ago", 12., t.t3))
                    .child(text("30 s", 12., t.t3))
                    .child(text("now", 12., t.t3)),
            )
            .into_any_element()
    }

    /// `room` is the window height: a short window keeps the name and button.
    fn power(&self, room: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let chosen = self.chosen.first().and_then(|k| self.app(k));
        let target = chosen
            .or_else(|| self.app(&self.selected))
            .filter(|a| matches!(a.kind, conn_core::Kind::App | conn_core::Kind::Game));
        let tight = room < px(820.);
        let mut body = card(&t)
            .w(px(300.))
            .p(px(if tight { 16. } else { 20. }))
            .gap(px(if tight { 10. } else { 14. }))
            .flex_1()
            .min_h_0()
            .overflow_hidden();
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon("bolt", 16., t.acct))
                .child(strong(
                    if chosen.is_some() {
                        "Power is going to"
                    } else {
                        "No app has been given all"
                    },
                    13.5,
                    t.t3,
                )),
        );
        let Some(app) = target else {
            return body
                .child(text("Pick an app on the Controls page.", 14., t.t2))
                .into_any_element();
        };
        let given = chosen.is_some() && self.wanted.contains_key(super::OTHERS);
        let words = if app.kind == conn_core::Kind::Game {
            "Anti-cheat protects this game, so Conn turns down the other apps and leaves the game alone."
        } else if given {
            "It runs at high priority and every other app is turned down."
        } else {
            "Give all turns other apps down so this one gets more."
        };
        let stat = |value: String, name: &'static str, label: &'static str| {
            div()
                .flex()
                .flex_col()
                .child(strong(value, 23., t.t1))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(icon(name, 12., t.t3))
                        .child(text(label, 12., t.t3)),
                )
        };
        let key = app.key.clone();
        body.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(self.app_tile(&app.key, 48.))
                .child(strong(app.name.clone(), 26., t.t1).min_w_0().truncate()),
        )
        .when(!tight, |el| el.child(text(words, 13.5, t.t2)))
        .when(!tight, |el| {
            el.child(
                div()
                    .flex()
                    .gap(px(22.))
                    .child(stat(format!("{:.0}%", app.cpu), "cpu", "CPU"))
                    .child(stat(
                        app.gpu
                            .map_or_else(|| "n/a".to_owned(), |g| format!("{g:.0}%")),
                        "gpu",
                        "GPU",
                    ))
                    .child(stat(
                        format!("{:.1}", app.ram as f64 / (1u64 << 30) as f64),
                        "ram",
                        "GB RAM",
                    )),
            )
        })
        .child(div().flex_1())
        .child(if given {
            button(&t, "stop-give", "power", "Stop giving all", Look::Quiet).on_click(cx.listener(
                |this, _, _, cx| {
                    this.all_off();
                    cx.notify();
                },
            ))
        } else {
            button(
                &t,
                "give",
                "bolt",
                format!("Give all to {}", app.name),
                Look::Main,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.ask_give_all(&key);
                cx.notify();
            }))
        })
        .into_any_element()
    }

    pub(super) fn overview(&mut self, room: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let cards: Vec<AnyElement> = Metric::ALL
            .into_iter()
            .map(|m| self.metric_card(m, cx))
            .collect();
        let guard = card(&t)
            .id("guard-card")
            .w(px(300.))
            .h(px(72.))
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(14.))
            .px(px(20.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.open(Page::Safety);
                cx.notify();
            }))
            .child(icon("shield", 24., t.ok))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(strong(
                        if self.demo {
                            "Hang guard"
                        } else {
                            "Hang guard is watching"
                        },
                        14.,
                        t.t1,
                    ))
                    .child(text("Ctrl+Alt+0 puts everything back", 12.5, t.t3)),
            );

        let mut top = self.choosable();
        top.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        let rows: Vec<AnyElement> = top
            .into_iter()
            .take(4)
            .enumerate()
            .map(|(i, app)| {
                let key = app.key.clone();
                let summary = self.limits(&app.key).summary();
                let cell = |name: &'static str, value: String| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .w(px(150.))
                        .child(icon(name, 14., t.t3))
                        .child(text(value, 13.5, t.t2))
                };
                div()
                    .id(("top", i))
                    .flex()
                    .items_center()
                    .h(px(36.))
                    .px(px(8.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|s| s.bg(Theme::alpha(t.t1, 0.07)))
                    .when(i > 0, |el| el.border_t_1().border_color(t.line))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected.clone_from(&key);
                        this.open(Page::Controls);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .flex_1()
                            .child(self.app_tile(&app.key, 28.))
                            .child(strong(app.name.clone(), 14., t.t1)),
                    )
                    .child(cell("cpu", format!("{:.0}% CPU", app.cpu)))
                    .child(cell(
                        "gpu",
                        app.gpu
                            .map_or_else(|| "GPU n/a".to_owned(), |g| format!("{g:.0}% GPU")),
                    ))
                    .child(cell("ram", super::widgets::gigabytes(app.ram)))
                    .child(
                        div()
                            .w(px(220.))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(icon("controls", 14., t.acct))
                            .child(
                                text(
                                    if summary.is_empty() {
                                        "Not changed".to_owned()
                                    } else {
                                        summary
                                    },
                                    13.,
                                    t.acct,
                                )
                                .min_w_0()
                                .truncate(),
                            ),
                    )
                    .into_any_element()
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(14.))
            .child(div().flex().flex_none().gap(px(14.)).children(cards))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(14.))
                    .child(self.chart(cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .h_full()
                            .gap(px(14.))
                            .child(self.power(room, cx))
                            .when(room >= px(820.), |el| el.child(guard)),
                    ),
            )
            .child(card(&t).flex_none().px(px(18.)).py(px(8.)).children(rows))
            .into_any_element()
    }
}

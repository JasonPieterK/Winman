//! Six live readings, one minute of the chosen one, and who has the power.

use super::widgets::Mirror as _;
use gpui::{
    AnyElement, App, Bounds, Context, IntoElement, ParentElement, Pixels, Rgba, Styled, Window,
    canvas, div, fill, prelude::*, px, relative,
};

use super::theme::Theme;
use super::widgets::{
    Look, Press as _, area, button, card, icon, net_rate, paint_area, rate, strong, text, tile,
};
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

    fn metric_card(&self, metric: Metric, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let head = self.head(metric);
        let on = metric == self.metric;
        let tail = self.trace(metric);
        card(&t)
            .id(("metric", metric as usize))
            .flex_1()
            .min_w_0()
            .h(px(match self.settings.cards.as_str() {
                "small" => 112.,
                "large" => 188.,
                _ => 148.,
            }))
            .p(px(14.))
            .gap(px(6.))
            .cursor_pointer()
            .when(on, |el| el.border_color(t.acc))
            .hover(|s| s.bg(Theme::alpha(t.t1, 0.09)))
            .on_press(cx.listener(move |this, _, _, cx| {
                this.metric = metric;
                cx.notify();
            }))
            .child(
                div()
                    .flex_rtl()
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
                    .flex_rtl()
                    .items_baseline()
                    .gap(px(5.))
                    .child(strong(head.big, 30., t.t1))
                    .child(text(head.unit, 13., t.t3)),
            )
            .child(div().flex_1().min_h_0().map(|el| {
                if head.known {
                    el.child(area(tail, 20.0, Theme::alpha(t.acc, 0.18), t.acc))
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
        let (parts, line) = if split {
            (Some(self.stack(metric)), Vec::new())
        } else {
            (None, self.trace(metric))
        };
        // Windows on top of the others on top of the chosen: drawn largest
        // first, each a flat colour.
        let colors: [Rgba; 3] = [t.acc, t.c2, t.c3];
        let soft = Theme::alpha(t.acc, 0.22);
        let (track, edge) = (t.well, t.acc);
        let plot = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                window.paint_quad(fill(bounds, track).corner_radii(px(10.)));
                match &parts {
                    Some(parts) => {
                        for i in (0..3).rev() {
                            let ink = colors[i].into();
                            paint_area(window, bounds, &parts[i], HISTORY as f32, ink, None);
                        }
                    }
                    None => {
                        let edge = Some(edge.into());
                        paint_area(window, bounds, &line, HISTORY as f32, soft, edge);
                    }
                }
            },
        )
        .size_full();

        let mut legend = div().flex_rtl().items_center().gap(px(14.));
        if split {
            for (name, ink, label) in [
                ("star", t.acc, "Chosen apps"),
                ("app_all", t.c2, "Other apps"),
                ("window", t.c3, "Windows"),
                ("free", t.t3, "Free"),
            ] {
                legend = legend.child(
                    div()
                        .flex_rtl()
                        .items_center()
                        .gap(px(6.))
                        .child(icon(name, 14., ink))
                        .child(text(label, 13., t.t3)),
                );
            }
        }
        let drift = self.glide().clamp(-1.0, 0.0) + 1.0;
        let marks = self.marks.iter().rev().take(3).filter_map(|(at, what)| {
            let age = (self.samples - at) as f32 + drift;
            (age < HISTORY as f32).then(|| {
                let x = 1.0 - age / HISTORY as f32;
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
                    .flex_rtl()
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
                    .flex_rtl()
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
            .gap(px(if tight { 10. } else { 12. }))
            .flex_1()
            .min_h_0()
            .overflow_hidden();
        body = body.child(
            div()
                .flex_rtl()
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
            "Anti-cheat game: Conn only turns down other apps."
        } else if given {
            "It runs at high priority and every other app is turned down."
        } else {
            "Give all turns other apps down so this one gets more."
        };
        let stat = |value: String, name: &'static str, label: &'static str| {
            div()
                .flex_rtl()
                .flex_col()
                .child(strong(value, 23., t.t1))
                .child(
                    div()
                        .flex_rtl()
                        .items_center()
                        .gap(px(5.))
                        .child(icon(name, 12., t.t3))
                        .child(text(label, 12., t.t3)),
                )
        };
        let key = app.key.clone();
        body.child(
            div()
                .flex_rtl()
                .flex_none()
                .items_center()
                .gap(px(12.))
                .child(self.app_tile(&app.key, 48.))
                .child(strong(app.name.clone(), 26., t.t1).min_w_0().truncate()),
        )
        // A short window leaves the words out whole, never half a line.
        .when(!tight, |el| {
            el.child(div().flex_none().child(text(words, 13.5, t.t2)))
        })
        .when(!tight, |el| {
            el.child(
                div()
                    .flex_rtl()
                    .flex_none()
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
        .child(
            div()
                .flex_rtl()
                .flex_col()
                .flex_none()
                .mt_auto()
                .child(if given {
                    button(&t, "stop-give", "power", "Stop giving all", Look::Quiet).on_press(
                        cx.listener(|this, _, _, cx| {
                            this.all_off();
                            cx.notify();
                        }),
                    )
                } else {
                    button(
                        &t,
                        "give",
                        "bolt",
                        format!("Give all to {}", app.name),
                        Look::Main,
                    )
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.ask_give_all(&key);
                        cx.notify();
                    }))
                }),
        )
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
            .row_rtl()
            .items_center()
            .gap(px(14.))
            .px(px(20.))
            .cursor_pointer()
            .on_press(cx.listener(|this, _, _, cx| {
                this.open(Page::Safety);
                cx.notify();
            }))
            .child(if self.settings.guard_off {
                icon("alert", 24., t.bad)
            } else {
                icon("shield", 24., t.ok)
            })
            .child(
                div()
                    .flex_rtl()
                    .flex_col()
                    .child(strong(
                        if self.settings.guard_off {
                            "Hang guard is off"
                        } else if self.demo {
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
                let mut summary = self.limits(&app.key).summary();
                if self.blocked.contains_key(&app.key) {
                    summary = format!("Partly blocked. {summary}");
                }
                let cell = |name: &'static str, value: String| {
                    div()
                        .flex_rtl()
                        .items_center()
                        .gap(px(7.))
                        .w(px(150.))
                        .child(icon(name, 14., t.t3))
                        .child(text(value, 13.5, t.t2))
                };
                div()
                    .id(("top", i))
                    .flex_rtl()
                    .items_center()
                    .h(px(36.))
                    .px(px(8.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|s| s.bg(Theme::alpha(t.t1, 0.07)))
                    .when(i > 0, |el| el.border_t_1().border_color(t.line))
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.selected.clone_from(&key);
                        this.open(Page::Controls);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_rtl()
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
                            .flex_rtl()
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

        let shows = |band: &str| !self.settings.overview_off.split(',').any(|b| b == band);
        let (show_cards, show_chart, show_apps) = (shows("cards"), shows("chart"), shows("apps"));
        // One tip a day, under everything.
        const TIPS: [&str; 5] = [
            "Tip: Ctrl+Alt+0 puts every control back, even if Conn stops answering.",
            "Tip: hold Ctrl on Processes to keep the list still while you click.",
            "Tip: Ctrl+1 to Ctrl+9 open the pages in the menu's order.",
            "Tip: scroll over a History graph to zoom, and drag it to move.",
            "Tip: test a limit on one app first, then keep it.",
        ];
        let day = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() / 86_400);
        let tip = TIPS[day as usize % TIPS.len()];
        div()
            .flex_rtl()
            .flex_col()
            .size_full()
            .gap(px(14.))
            .when(show_cards, |el| {
                el.child(div().flex_rtl().flex_none().gap(px(14.)).children(cards))
            })
            .when(!show_chart, |el| el.justify_start())
            .child(
                div()
                    .flex_rtl()
                    .when(!show_chart, |el| el.hidden())
                    .flex_1()
                    .min_h_0()
                    .gap(px(14.))
                    .child(self.chart(cx))
                    .child(
                        div()
                            .flex_rtl()
                            .flex_col()
                            .flex_none()
                            .h_full()
                            .gap(px(14.))
                            .child(self.power(room, cx))
                            .when(room >= px(820.), |el| el.child(guard)),
                    ),
            )
            .when(show_apps, |el| {
                el.child(card(&t).flex_none().px(px(18.)).py(px(8.)).children(rows))
            })
            // Only where there is height to spare.
            .when(room >= px(940.), |el| el.child(text(tip, 12., t.t3)))
            .into_any_element()
    }
}

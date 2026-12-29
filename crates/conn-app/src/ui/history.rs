//! The past thirty days: one lane per reading, a heat map of the hours and
//! who was busy at any moment.

use super::widgets::Mirror as _;
use conn_core::history::{EVERY, Record};
use conn_core::when;
use gpui::{
    AnyElement, App, Bounds, Context, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Pixels, Styled, Window, canvas, div, prelude::*, px, relative,
};

use super::theme::Theme;
use super::widgets::{Look, button, card, gigabytes, icon, net_rate, rate, spark, strong, text};
use super::{Conn, Dialog, Metric};

/// Name and seconds.
pub const RANGES: [(&str, u64); 6] = [
    ("5 min", 5 * 60),
    ("1 hour", 60 * 60),
    ("6 hours", 6 * 60 * 60),
    ("24 hours", 24 * 60 * 60),
    ("7 days", 7 * 24 * 60 * 60),
    ("30 days", 30 * 24 * 60 * 60),
];
const COLUMNS: usize = 120;

fn value(r: &Record, metric: Metric) -> f64 {
    match metric {
        Metric::Cpu => f64::from(r.cpu),
        Metric::Gpu => f64::from(r.gpu),
        Metric::Ram => r.ram as f64,
        Metric::Vram => r.vram as f64,
        Metric::Disk => r.disk as f64,
        Metric::Net => r.net as f64,
    }
}

fn shown(metric: Metric, v: f64) -> String {
    match metric {
        Metric::Cpu | Metric::Gpu => format!("{v:.0}%"),
        Metric::Ram | Metric::Vram => gigabytes(v as u64),
        Metric::Disk | Metric::Net => {
            let how = if metric == Metric::Net {
                net_rate
            } else {
                rate
            };
            let (n, unit) = how(v as u64);
            format!("{n} {unit}")
        }
    }
}

fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} s ago"),
        60..3600 => format!("{} min ago", seconds / 60),
        _ => format!("{} h {} min ago", seconds / 3600, seconds / 60 % 60),
    }
}

impl Conn {
    /// The last second the graphs show: now, or earlier after stepping back.
    fn range_end(&self) -> u64 {
        let last = self.records.last().map_or(0, |r| r.time);
        last.saturating_sub(self.back)
    }

    /// The record with the highest CPU in each slice of the range.
    fn slices(&self) -> Vec<Option<&Record>> {
        let span = RANGES[self.range].1;
        let end = self.range_end();
        let start = end.saturating_sub(span);
        let columns = COLUMNS.min((span / EVERY) as usize);
        let mut slices: Vec<Option<&Record>> = vec![None; columns];
        for record in self.records.iter().rev().skip_while(|r| r.time > end) {
            if record.time <= start {
                break;
            }
            let at = ((record.time - start - 1) * columns as u64 / span) as usize;
            let slot = &mut slices[at.min(columns - 1)];
            if slot.is_none_or(|old| record.cpu > old.cpu) {
                *slot = Some(record);
            }
        }
        slices
    }

    fn lane(
        &self,
        metric: Metric,
        slices: &[Option<&Record>],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        // Following a program, the processor graph shows only its share.
        let follow = self.follow.as_deref().filter(|_| metric == Metric::Cpu);
        let read = |r: &Record| match follow {
            Some(name) => r
                .top
                .iter()
                .find(|(n, _)| n == name)
                .map_or(0.0, |(_, cpu)| f64::from(*cpu)),
            None => value(r, metric),
        };
        let peak = slices.iter().flatten().map(|r| read(r)).fold(0.0, f64::max);
        let top = match metric {
            Metric::Cpu | Metric::Gpu => 100.0,
            Metric::Ram => self.reading.ram_total as f64,
            Metric::Vram => self.reading.vram_total.unwrap_or(0) as f64,
            Metric::Disk | Metric::Net => peak,
        }
        .max(1.0);
        let line: Vec<f32> = slices
            .iter()
            .map(|r| r.map_or(0.0, |r| (read(r) / top) as f32))
            .collect();
        let entity = cx.entity();
        let count = slices.len();
        let input = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                let view = entity.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, _, _, cx| {
                    if e.button == MouseButton::Left && bounds.contains(&e.position) {
                        let x = (e.position.x - bounds.origin.x) / bounds.size.width;
                        view.update(cx, |this, cx| {
                            this.moment = Some(((x * count as f32) as usize).min(count - 1));
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let marker = self.moment.filter(|m| *m < count).map(|m| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative((m as f32 + 0.5) / count as f32))
                .border_l_1()
                .border_color(t.t1)
        });
        card(&t)
            .flex_1()
            .min_h(px(72.))
            .row_rtl()
            .items_center()
            .gap(px(14.))
            .px(px(16.))
            .py(px(10.))
            .child(
                div()
                    .flex_rtl()
                    .flex_col()
                    .w(px(128.))
                    .flex_none()
                    .child(
                        div()
                            .flex_rtl()
                            .items_center()
                            .gap(px(8.))
                            .child(icon(metric.icon(), 15., t.acct))
                            .child(strong(metric.name(), 13., t.t1)),
                    )
                    .child(text(format!("peak {}", shown(metric, peak)), 12., t.t3)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .h_full()
                    .cursor_pointer()
                    .child(spark(line, t.c3, t.acc, 0))
                    .children(marker)
                    .child(input),
            )
            .into_any_element()
    }

    fn moment_panel(&self, slices: &[Option<&Record>], cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let end = self.records.last().map_or(0, |r| r.time);
        let picked = self
            .moment
            .and_then(|m| slices.get(m).copied().flatten())
            .or_else(|| slices.iter().rev().copied().flatten().next());
        let panel = card(&t)
            .w(px(268.))
            .flex_none()
            .h_full()
            .p(px(16.))
            .gap(px(8.))
            .overflow_hidden();
        let Some(r) = picked else {
            return panel
                .child(text(
                    "No records yet. One is added every 5 seconds.",
                    13.,
                    t.t3,
                ))
                .into_any_element();
        };
        let when = if r.time >= end {
            "Latest record".to_owned()
        } else {
            ago(end - r.time)
        };
        let stamp = when::stamp(r.time, when::local_offset());
        let line = |name: String, v: String| {
            div()
                .flex_rtl()
                .gap(px(8.))
                .py(px(6.))
                .border_t_1()
                .border_color(t.line)
                .child(text(name, 13., t.t2).flex_1().min_w_0().truncate())
                .child(strong(v, 13., t.t1))
        };
        panel
            .id("moment")
            .overflow_y_scroll()
            .child(strong(when, 17., t.t1))
            .child(text(stamp, 12., t.t3))
            .children(
                Metric::ALL
                    .into_iter()
                    .map(|m| line(m.name().to_owned(), shown(m, value(r, m)))),
            )
            .child(
                div()
                    .pt(px(10.))
                    .child(strong("Busiest apps, CPU", 13., t.acct)),
            )
            .child(text("Click one to follow it in the CPU graph.", 11.5, t.t3))
            .children(r.top.iter().enumerate().map(|(i, (name, cpu))| {
                let on = self.follow.as_ref() == Some(name);
                let chosen = name.clone();
                line(name.clone(), format!("{cpu:.1}%"))
                    .id(("follow", i))
                    .cursor_pointer()
                    .when(on, |el| el.bg(t.well))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.follow = (!on).then(|| chosen.clone());
                        cx.notify();
                    }))
            }))
            .into_any_element()
    }

    /// One square per hour of the last thirty days: the darker, the busier.
    fn heat_map(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let offset = when::local_offset();
        let last = self.records.last().map_or(0, |r| r.time);
        let (today, _) = when::day_and_hour(last, offset);
        // Sum and count of CPU for each hour of each day, newest day first.
        let mut cells = vec![[(0.0f32, 0u32, 0u64); 24]; 30];
        for r in &self.records {
            let (day, hour) = when::day_and_hour(r.time, offset);
            if let Ok(row) = usize::try_from(today - day)
                && row < cells.len()
            {
                let cell = &mut cells[row][hour as usize];
                *cell = (cell.0 + r.cpu, cell.1 + 1, r.time);
            }
        }
        let hours = div()
            .flex_rtl()
            .gap(px(3.))
            .child(div().w(px(84.)).flex_none())
            .children((0..24).map(|h| div().flex_1().child(text(format!("{h:02}"), 10.5, t.t3))));
        let rows = cells.into_iter().enumerate().map(|(row, day)| {
            let squares = day.into_iter().enumerate().map(|(hour, (sum, n, time))| {
                let square = div()
                    .id(("heat", row * 24 + hour))
                    .flex_1()
                    .h(px(15.))
                    .rounded(px(4.));
                if n == 0 {
                    return square.bg(Theme::alpha(t.t1, 0.05)).into_any_element();
                }
                let share = (sum / n as f32 / 100.0).clamp(0.0, 1.0);
                square
                    .bg(Theme::alpha(t.acc, 0.12 + 0.88 * share))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // The graphs of the hour that was clicked.
                        let last = this.records.last().map_or(0, |r| r.time);
                        this.back = last.saturating_sub(time);
                        this.range = 1;
                        this.heat = false;
                        this.moment = None;
                        cx.notify();
                    }))
                    .into_any_element()
            });
            div()
                .flex_rtl()
                .gap(px(3.))
                .items_center()
                .child(div().w(px(84.)).flex_none().child(text(
                    when::day_name(today - row as i64),
                    11.,
                    t.t2,
                )))
                .children(squares)
        });
        card(&t)
            .id("heat-map")
            .flex_1()
            .min_h_0()
            .p(px(16.))
            .gap(px(3.))
            .overflow_y_scroll()
            .child(strong("Average CPU in each hour", 14., t.t1))
            .child(hours)
            .children(rows)
            .into_any_element()
    }

    fn export_history(&mut self) {
        let offset = when::local_offset();
        let mut out = String::from(
            "Time,CPU %,GPU %,Memory bytes,GPU memory bytes,Disk bytes per second,\
             Network bytes per second,Busiest app,Its CPU %\r\n",
        );
        for r in &self.records {
            let (name, cpu) = r
                .top
                .first()
                .map_or((String::new(), String::new()), |(n, c)| {
                    (format!("\"{}\"", n.replace('"', "\"\"")), format!("{c:.1}"))
                });
            out += &format!(
                "{},{:.1},{:.1},{},{},{},{},{name},{cpu}\r\n",
                when::iso(r.time, offset),
                r.cpu,
                r.gpu,
                r.ram,
                r.vram,
                r.disk,
                r.net,
            );
        }
        self.save_document("conn-history.csv", &out);
    }

    pub(super) fn history_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let small = |id: &'static str, glyph: &str, label: &'static str, on: bool| {
            button(
                &t,
                id,
                glyph,
                label,
                if on { Look::Main } else { Look::Quiet },
            )
            .h(px(34.))
            .px(px(12.))
        };
        let names: Vec<&str> = RANGES.iter().map(|r| r.0).collect();
        let ranges = self.segments(
            "range",
            &names,
            self.range,
            72.,
            true,
            |this, i| {
                this.range = i;
                this.moment = None;
                this.heat = false;
            },
            cx,
        );
        let span = RANGES[self.range].1;
        let heat = self.heat;
        let toolbar =
            div()
                .flex_rtl()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .child(ranges)
                .child(
                    small("earlier", "undo", "Earlier", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let first = this.records.first().map_or(0, |r| r.time);
                            if this.range_end().saturating_sub(span) > first {
                                this.back += span / 2;
                                this.moment = None;
                            }
                            cx.notify();
                        },
                    )),
                )
                .child(
                    small("later", "chevron", "Later", false)
                        .when(self.back == 0, |el| el.opacity(0.4))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.back = this.back.saturating_sub(span / 2);
                            this.moment = None;
                            cx.notify();
                        })),
                )
                .child(div().flex_1())
                .when_some(self.follow.clone(), |el, name| {
                    el.child(text(format!("Following {name}"), 12.5, t.acct))
                        .child(small("unfollow", "x", "Stop following", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.follow = None;
                                cx.notify();
                            }),
                        ))
                })
                .child(
                    small("history-clear", "x_box", "Clear", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.dialog = Some(Dialog::ClearHistory);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    small("heat", "layers", "Heat map", heat).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.heat = !heat;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    small("history-csv", "download", "Export CSV", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.export_history();
                            cx.notify();
                        },
                    )),
                );
        let body = if heat {
            self.heat_map(cx)
        } else {
            let slices = self.slices();
            let lanes: Vec<AnyElement> = Metric::ALL
                .into_iter()
                .map(|m| self.lane(m, &slices, cx))
                .collect();
            let panel = self.moment_panel(&slices, cx);
            let end = self.range_end();
            let offset = when::local_offset();
            div()
                .flex_rtl()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(px(8.))
                .child(text(
                    format!(
                        "{} to {}. Click a graph to see that moment. Conn records only while \
                         it is open.",
                        when::stamp(end.saturating_sub(span), offset),
                        when::stamp(end, offset),
                    ),
                    12.5,
                    t.t3,
                ))
                .child(
                    div()
                        .flex_rtl()
                        .flex_1()
                        .min_h_0()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_rtl()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .gap(px(8.))
                                .children(lanes),
                        )
                        .child(panel),
                )
                .into_any_element()
        };
        div()
            .flex_rtl()
            .flex_col()
            .size_full()
            .gap(px(10.))
            .child(toolbar)
            .child(body)
            .into_any_element()
    }
}

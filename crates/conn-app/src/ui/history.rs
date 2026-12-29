//! The past day, one lane per reading, and who was busy at any moment.

use conn_core::history::{EVERY, Record};
use gpui::{
    AnyElement, App, Bounds, Context, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Pixels, Styled, Window, canvas, div, px, relative,
};

use super::widgets::{card, gigabytes, icon, rate, spark, strong, text};
use super::{Conn, Metric};

/// Name and seconds.
pub const RANGES: [(&str, u64); 4] = [
    ("5 min", 5 * 60),
    ("1 hour", 60 * 60),
    ("6 hours", 6 * 60 * 60),
    ("24 hours", 24 * 60 * 60),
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
            let (n, unit) = rate(v as u64);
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
    /// The record with the highest CPU in each slice of the range.
    fn slices(&self) -> Vec<Option<&Record>> {
        let span = RANGES[self.range].1;
        let end = self.records.last().map_or(0, |r| r.time);
        let start = end.saturating_sub(span);
        let columns = COLUMNS.min((span / EVERY) as usize);
        let mut slices: Vec<Option<&Record>> = vec![None; columns];
        for record in self.records.iter().rev() {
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
        let peak = slices
            .iter()
            .flatten()
            .map(|r| value(r, metric))
            .fold(0.0, f64::max);
        let top = match metric {
            Metric::Cpu | Metric::Gpu => 100.0,
            Metric::Ram => self.reading.ram_total as f64,
            Metric::Vram => self.reading.vram_total.unwrap_or(0) as f64,
            Metric::Disk | Metric::Net => peak,
        }
        .max(1.0);
        let line: Vec<f32> = slices
            .iter()
            .map(|r| r.map_or(0.0, |r| (value(r, metric) / top) as f32))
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
            .flex_row()
            .items_center()
            .gap(px(14.))
            .px(px(16.))
            .py(px(10.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(128.))
                    .flex_none()
                    .child(
                        div()
                            .flex()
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

    fn moment_panel(&self, slices: &[Option<&Record>]) -> AnyElement {
        let t = self.theme;
        let end = self.records.last().map_or(0, |r| r.time);
        let picked = self
            .moment
            .and_then(|m| slices.get(m).copied().flatten())
            .or_else(|| self.records.last());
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
        let line = |name: String, v: String| {
            div()
                .flex()
                .gap(px(8.))
                .py(px(6.))
                .border_t_1()
                .border_color(t.line)
                .child(text(name, 13., t.t2).flex_1().min_w_0().truncate())
                .child(strong(v, 13., t.t1))
        };
        panel
            .child(strong(when, 17., t.t1))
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
            .children(
                r.top
                    .iter()
                    .map(|(name, cpu)| line(name.clone(), format!("{cpu:.1}%"))),
            )
            .into_any_element()
    }

    pub(super) fn history_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let ranges = self.segments(
            "range",
            &["5 min", "1 hour", "6 hours", "24 hours"],
            self.range,
            84.,
            true,
            |this, i| {
                this.range = i;
                this.moment = None;
            },
            cx,
        );
        let slices = self.slices();
        let lanes: Vec<AnyElement> = Metric::ALL
            .into_iter()
            .map(|m| self.lane(m, &slices, cx))
            .collect();
        let panel = self.moment_panel(&slices);
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(14.))
                    .child(ranges)
                    .child(
                        text(
                            "Click a graph to see that moment. Conn records only while it is open.",
                            12.5,
                            t.t3,
                        )
                        .flex_1()
                        .min_w_0(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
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
    }
}

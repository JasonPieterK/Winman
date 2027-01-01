//! The past weeks: one lane per reading, a heat map of the hours and
//! who was busy at any moment.

use super::widgets::Mirror as _;
use conn_core::history::{EVERY, Record};
use conn_core::when;
use gpui::{
    AnyElement, App, Bounds, Context, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, Pixels, ScrollEvent, Styled, Window, canvas, div, prelude::*, px, relative,
};

use super::theme::Theme;
use super::widgets::{
    Look, Press as _, area, button, card, gigabytes, icon, net_rate, rate, spaced, spark, stack,
    strong, text,
};
use super::{Conn, Dialog, Metric, Words};
use crate::worker::Command;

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

/// A graph being dragged to another place, by its number.
struct Lane(usize);
/// The least time the graphs can cover.
const SHORTEST: u64 = 60;

/// A small switch for one graph.
fn small_chip(t: &Theme, i: usize, label: &'static str, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(("lane-chip", i))
        .flex_rtl()
        .items_center()
        .gap(px(6.))
        .h(px(28.))
        .px(px(10.))
        .rounded(px(14.))
        .border_1()
        .border_color(if on { t.acc } else { t.line })
        .cursor_pointer()
        .when(on, |el| el.child(icon("check", 12., t.acct)))
        .child(text(label, 12.5, if on { t.t1 } else { t.t3 }))
}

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

/// Each app's part of one reading in a record. Records of older versions name
/// apps for the processor only.
fn parts_of(r: &Record, metric: Metric) -> &[(std::sync::Arc<str>, f32)] {
    match metric {
        Metric::Cpu => &r.top,
        Metric::Gpu => &r.by_app[0],
        Metric::Ram => &r.by_app[1],
        Metric::Vram => &r.by_app[2],
        Metric::Disk => &r.by_app[3],
        Metric::Net => &r.by_app[4],
    }
}

/// The five apps with the largest share of any one reading, by name so that a
/// change of rank alone does not change a colour.
fn chosen_apps(slices: &[Option<&Record>]) -> Vec<String> {
    let mut best: std::collections::HashMap<&str, f64> = Default::default();
    for metric in Metric::ALL {
        let total: f64 = slices.iter().flatten().map(|r| value(r, metric)).sum();
        let mut sums: std::collections::HashMap<&str, f64> = Default::default();
        for r in slices.iter().flatten() {
            for (name, v) in parts_of(r, metric) {
                *sums.entry(name).or_default() += f64::from(*v);
            }
        }
        for (name, sum) in sums {
            let share = sum / total.max(1.0);
            let slot = best.entry(name).or_default();
            *slot = slot.max(share);
        }
    }
    let mut ranked: Vec<(&str, f64)> = best.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let mut names: Vec<String> = ranked.iter().take(5).map(|a| a.0.to_owned()).collect();
    names.sort();
    names
}

/// One bar in parts: each chosen app that is in it, by its number, and the rest
/// (`None`). The parts never add up to more than the total: memory that apps
/// share, for one, would be counted twice.
fn split(r: &Record, metric: Metric, apps: &[String]) -> Vec<(Option<usize>, f64, f64)> {
    let total = value(r, metric);
    let found: Vec<(usize, f64)> = apps
        .iter()
        .enumerate()
        .filter_map(|(i, app)| {
            let sum: f64 = parts_of(r, metric)
                .iter()
                .filter(|p| *p.0 == **app)
                .map(|p| f64::from(p.1))
                .sum();
            (sum > 0.0).then_some((i, sum))
        })
        .collect();
    let sum: f64 = found.iter().map(|p| p.1).sum();
    let fit = if sum > total { total / sum } else { 1.0 };
    // (app, its reading, the height it takes)
    let mut parts: Vec<(Option<usize>, f64, f64)> = found
        .into_iter()
        .map(|(i, v)| (Some(i), v, v * fit))
        .collect();
    let rest = (total - sum).max(0.0);
    if rest > 0.0 || parts.is_empty() {
        parts.push((None, rest, rest));
    }
    parts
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

fn length(seconds: u64) -> String {
    match seconds {
        s if s < 120 => format!("{s} seconds"),
        s if s < 7200 => format!("{} minutes", s / 60),
        s => format!("{} hours", s / 3600),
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
    /// Keep the history settings and tell the recorder.
    pub(super) fn store_history(&mut self) {
        self.store_settings();
        self.send(Command::History {
            top: self.settings.history_top,
            days: self.settings.history_days,
            mb: self.settings.history_mb,
            folder: self.settings.history_folder.clone(),
        });
    }

    /// Show the days that were typed, "from to until".
    pub(super) fn show_dates(&mut self, typed: &str) {
        let offset = when::local_offset();
        // Typed dates are taken on today's clock.
        let (from, to) = typed.split_once(" to ").unwrap_or((typed, typed));
        let span = when::parse(from, offset, false)
            .zip(when::parse(to, offset, true))
            .filter(|(from, to)| to > from);
        let Some((from, to)) = span else {
            self.notice = Some("Type dates like 2026-12-01 to 2026-12-03.".to_owned());
            return;
        };
        let last = self.records.last().map_or(0, |r| r.time);
        self.span = (to - from).max(SHORTEST);
        self.back = last.saturating_sub(to);
        self.range = usize::MAX;
        self.moment = None;
        self.heat = false;
    }

    /// Cover half or twice the time, around the same end.
    pub(super) fn zoom(&mut self, closer: bool) {
        let most = conn_core::history::keep_for(self.settings.history_days);
        self.span = if closer {
            (self.span / 2).max(SHORTEST)
        } else {
            (self.span * 2).min(most)
        };
        self.range = RANGES
            .iter()
            .position(|r| r.1 == self.span)
            .unwrap_or(usize::MAX);
        self.moment = None;
    }

    /// Move the graphs by a share of their width; a positive share goes back.
    pub(super) fn pan(&mut self, share: f32) {
        let first = self.records.first().map_or(0, |r| r.time);
        let last = self.records.last().map_or(0, |r| r.time);
        let most = (last - first).saturating_sub(self.span);
        let step = (share * self.span as f32) as i64;
        self.back = self.back.saturating_add_signed(step).min(most);
        self.moment = None;
    }

    /// Why there is nothing around a time.
    fn gap_reason(&self, time: u64) -> String {
        let before = self.records.iter().rev().find(|r| r.time <= time);
        let after = self.records.iter().find(|r| r.time > time);
        let from = before.map_or(0, |r| r.time);
        let to = after.map_or(u64::MAX, |r| r.time);
        let said = |words: &str| {
            self.notes
                .iter()
                .any(|n| n.time > from && n.time <= to && n.words == words)
        };
        if before.is_none() {
            "This is before the history begins."
        } else if said("PC started") {
            "The PC was off or restarted."
        } else if said("PC woke from sleep") {
            "The PC was asleep."
        } else {
            "Conn was closed."
        }
        .to_owned()
    }

    /// The first second and the length of the graphs' slices.
    fn slice_times(&self, count: usize) -> (u64, u64) {
        let start = self.range_end().saturating_sub(self.span);
        (start, (self.span / count.max(1) as u64).max(1))
    }

    /// Takes clicks, the wheel and dragging over a graph.
    fn input(
        &self,
        count: usize,
        lane: Option<usize>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let entity = cx.entity();
        canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                let across = move |position: gpui::Point<Pixels>| {
                    (position.x - bounds.origin.x) / bounds.size.width
                };
                let view = entity.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, _, _, cx| {
                    if e.button == MouseButton::Left && bounds.contains(&e.position) {
                        let x = across(e.position);
                        view.update(cx, |this, cx| {
                            this.moment = Some(((x * count as f32) as usize).min(count - 1));
                            this.history_drag = Some(x);
                            cx.notify();
                        });
                    }
                });
                let view = entity.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, _, _, cx| {
                    if !bounds.contains(&e.position) {
                        view.update(cx, |this, cx| {
                            if lane.is_some() && this.hover.map(|h| h.0) == lane {
                                this.hover = None;
                                cx.notify();
                            }
                        });
                        return;
                    }
                    let x = across(e.position);
                    let up = (bounds.bottom() - e.position.y) / bounds.size.height;
                    view.update(cx, |this, cx| {
                        let slice = ((x * count as f32) as usize).min(count - 1);
                        let hover = lane.map(|l| (l, slice, (up * 1000.0) as u32));
                        if hover.is_some() && this.hover != hover {
                            this.hover = hover;
                            cx.notify();
                        }
                        let Some(from) = this.history_drag else {
                            return;
                        };
                        if e.pressed_button != Some(MouseButton::Left) {
                            this.history_drag = None;
                        } else if (x - from).abs() >= 0.01 {
                            this.pan(x - from);
                            this.history_drag = Some(x);
                            cx.notify();
                        }
                    });
                });
                let view = entity.clone();
                window.on_mouse_event(move |e: &ScrollEvent, _, _, cx| {
                    if !bounds.contains(&e.position) {
                        return;
                    }
                    let moved = e.delta.pixel_delta(px(20.));
                    let (across, turned) = (f32::from(moved.x), f32::from(moved.y));
                    // Sideways, as on a touchpad, moves through time.
                    if across.abs() > turned.abs() {
                        let share = across / f32::from(bounds.size.width).max(1.0);
                        view.update(cx, |this, cx| {
                            this.pan(share);
                            cx.notify();
                        });
                    } else if turned != 0.0 {
                        view.update(cx, |this, cx| {
                            this.zoom(turned > 0.0);
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// The line where a moment is picked.
    fn marker(&self, count: usize) -> Option<gpui::Div> {
        let t = self.theme;
        self.moment.filter(|m| *m < count).map(|m| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative((m as f32 + 0.5) / count as f32))
                .border_l_1()
                .border_color(t.t1)
        })
    }

    /// When the processor or the memory stayed nearly full for half a minute.
    fn high_times(&self) -> Vec<(u64, String)> {
        use conn_core::history::stretches;
        let total = self.reading.ram_total.max(1) as f32;
        let cpu = stretches(&self.records, 30, |r| r.cpu)
            .into_iter()
            .map(|s| ("Processor", s));
        let ram = stretches(&self.records, 30, |r| r.ram as f32 / total * 100.0)
            .into_iter()
            .map(|s| ("Memory", s));
        cpu.chain(ram)
            .map(|(what, s)| {
                (
                    s.from,
                    format!(
                        "{what} stayed high for {}, up to {:.0}%",
                        length(s.to - s.from),
                        s.peak
                    ),
                )
            })
            .collect()
    }

    /// Dots where something happened.
    fn event_lane(&self, count: usize, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let (start, _) = self.slice_times(count);
        let span = self.span.max(1);
        let dots = self
            .notes
            .iter()
            .filter(|n| n.time > start && n.time <= start + span)
            .map(|n| {
                div()
                    .absolute()
                    .top(px(4.))
                    .left(relative((n.time - start) as f32 / span as f32))
                    .size(px(8.))
                    .rounded(px(4.))
                    .bg(t.acc)
            });
        let high = self
            .high_times()
            .into_iter()
            .filter(|(time, _)| *time > start && *time <= start + span)
            .map(|(time, _)| {
                div()
                    .absolute()
                    .top(px(4.))
                    .left(relative((time - start) as f32 / span as f32))
                    .size(px(8.))
                    .rounded(px(2.))
                    .bg(t.bad)
            });
        div()
            .flex_rtl()
            .flex_none()
            .row_rtl()
            .items_center()
            .gap(px(14.))
            .px(px(16.))
            .child(
                div()
                    .w(px(128.))
                    .flex_none()
                    .child(text("Events", 12., t.t3)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .h(px(16.))
                    .children(dots)
                    .children(high)
                    .child(self.input(count, None, cx)),
            )
    }

    /// Every chosen reading in one graph, each to its own scale.
    fn overlaid(&self, slices: &[Option<&Record>], cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let colors = [t.acc, t.ok, t.bad, t.t1, t.t3, gpui::rgb(0x6f_a8ff)];
        let count = slices.len();
        let mut keys = div().flex_rtl().flex_wrap().gap(px(14.));
        let mut layers = div().relative().flex_1().min_h_0().cursor_pointer();
        for (i, metric) in self.lanes_shown().into_iter().enumerate() {
            let color = colors[i % colors.len()];
            let (line, peak) = self.line_of(metric, slices);
            keys = keys.child(
                div()
                    .flex_rtl()
                    .items_center()
                    .gap(px(6.))
                    .child(div().size(px(10.)).rounded(px(5.)).bg(color))
                    .child(text(
                        format!("{}, peak {}", metric.name(), shown(metric, peak)),
                        12.,
                        t.t2,
                    )),
            );
            // Slices a second apart, so the graph spans all of them.
            let points = spaced(&line, 1.0, 0.0);
            let across = (count.max(2) - 1) as f32;
            layers = layers.child(div().absolute().top_0().left_0().size_full().child(area(
                points,
                across,
                gpui::Rgba { a: 0.0, ..color },
                color,
            )));
        }
        card(&t)
            .flex_1()
            .min_h_0()
            .p(px(16.))
            .gap(px(10.))
            .child(keys)
            .child(
                layers
                    .children(self.marker(count))
                    .child(self.input(count, None, cx)),
            )
            .into_any_element()
    }

    /// Every graph's number, in the order the user put them.
    fn lane_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = self
            .settings
            .lane_order
            .split(',')
            .filter_map(|n| n.parse().ok())
            .filter(|&n| n < Metric::ALL.len())
            .collect();
        order.dedup();
        for n in 0..Metric::ALL.len() {
            if !order.contains(&n) {
                order.push(n);
            }
        }
        order
    }

    /// Put one graph where another is.
    fn move_lane(&mut self, from: usize, to: usize) {
        let mut order = self.lane_order();
        let (Some(a), Some(b)) = (
            order.iter().position(|&n| n == from),
            order.iter().position(|&n| n == to),
        ) else {
            return;
        };
        let moved = order.remove(a);
        order.insert(b, moved);
        self.settings.lane_order = order
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        self.store_settings();
    }

    fn lanes_shown(&self) -> Vec<Metric> {
        self.lane_order()
            .into_iter()
            .filter(|i| self.lanes_off & (1 << i) == 0)
            .map(|i| Metric::ALL[i])
            .collect()
    }

    /// A reading over the slices, as shares of its top, and its peak.
    fn line_of(&self, metric: Metric, slices: &[Option<&Record>]) -> (Vec<f32>, f64) {
        // Following a program, the processor graph shows only its share.
        let follow = self.follow.as_deref().filter(|_| metric == Metric::Cpu);
        let read = |r: &Record| match follow {
            Some(name) => r
                .top
                .iter()
                .find(|(n, _)| **n == *name)
                .map_or(0.0, |(_, cpu)| f64::from(*cpu)),
            None => value(r, metric),
        };
        let peak = slices.iter().flatten().map(|r| read(r)).fold(0.0, f64::max);
        let top = self.top_of(metric, peak);
        let line = slices
            .iter()
            .map(|r| r.map_or(0.0, |r| (read(r) / top) as f32))
            .collect();
        (line, peak)
    }

    /// The value at the top of a graph.
    fn top_of(&self, metric: Metric, peak: f64) -> f64 {
        match metric {
            Metric::Cpu | Metric::Gpu => 100.0,
            Metric::Ram => self.reading.ram_total as f64,
            Metric::Vram => self.reading.vram_total.unwrap_or(0) as f64,
            Metric::Disk | Metric::Net => peak,
        }
        .max(1.0)
    }

    /// Which colour is which app.
    fn legend(&self, apps: &[String]) -> gpui::Div {
        let t = self.theme;
        let colors = t.apps();
        div()
            .flex_rtl()
            .flex_wrap()
            .flex_none()
            .gap(px(14.))
            .children(
                apps.iter()
                    .map(String::as_str)
                    .chain(["Other apps"])
                    .enumerate()
                    .map(|(i, name)| {
                        let color = if i < apps.len() { colors[i] } else { t.c3 };
                        div()
                            .flex_rtl()
                            .items_center()
                            .gap(px(6.))
                            .child(div().size(px(10.)).rounded(px(3.)).bg(color))
                            .child(text(name.to_owned(), 12., t.t2))
                    }),
            )
    }

    /// The last second the graphs show: now, or earlier after stepping back.
    fn range_end(&self) -> u64 {
        let last = self.records.last().map_or(0, |r| r.time);
        last.saturating_sub(self.back)
    }

    /// The record with the highest CPU in each slice of the range.
    fn slices(&self) -> Vec<Option<&Record>> {
        let span = self.span.max(SHORTEST);
        let end = self.range_end();
        let start = end.saturating_sub(span);
        let columns = COLUMNS.min((span / EVERY) as usize).max(1);
        let mut slices: Vec<Option<&Record>> = vec![None; columns];
        for record in self.records.iter().rev().skip_while(|r| r.time > end) {
            if record.time <= start {
                break;
            }
            let at = ((record.time - start - 1) * columns as u64 / span) as usize;
            let slot = &mut slices[at.min(columns - 1)];
            let high = |r: &Record| r.peaks.map_or(r.cpu, |p| p.0);
            if slot.is_none_or(|old| high(record) > high(old)) {
                *slot = Some(record);
            }
        }
        slices
    }

    fn lane(
        &self,
        metric: Metric,
        slices: &[Option<&Record>],
        apps: &[String],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let (_, peak) = self.line_of(metric, slices);
        let top = self.top_of(metric, peak);
        let colors = t.apps();
        let color = |app: Option<usize>| app.map_or(t.c3, |i| colors[i]);
        // Following a program, the processor graph shows only its share.
        let follow = self.follow.as_deref().filter(|_| metric == Metric::Cpu);
        let parts = |r: &Record| match follow {
            Some(name) => {
                let v = r
                    .top
                    .iter()
                    .find(|p| *p.0 == *name)
                    .map_or(0.0, |p| f64::from(p.1));
                vec![(apps.iter().position(|a| a == name), v, v)]
            }
            None => split(r, metric, apps),
        };
        let bars = slices
            .iter()
            .map(|r| {
                r.map_or_else(
                    || vec![(t.c3, 0.0)],
                    |r| {
                        parts(r)
                            .into_iter()
                            .map(|(app, _, h)| (color(app), (h / top) as f32))
                            .collect()
                    },
                )
            })
            .collect();
        let count = slices.len();
        let number = Metric::ALL.iter().position(|&m| m == metric).unwrap_or(0);
        let tall = self.settings.lanes_tall & (1 << number) != 0;
        card(&t)
            .map(|el| {
                if tall {
                    // Two and a half shares of the height, to one for the others.
                    let mut el = el.flex_1();
                    el.style().flex_grow = Some(2.5);
                    el
                } else {
                    el.flex_1()
                }
            })
            .min_h(px(72.))
            .row_rtl()
            .items_center()
            .gap(px(14.))
            .px(px(16.))
            .py(px(10.))
            .child(
                div()
                    .id(("lane", number))
                    .flex_rtl()
                    .flex_col()
                    .w(px(128.))
                    .flex_none()
                    .cursor_pointer()
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.settings.lanes_tall ^= 1 << number;
                        this.store_settings();
                        cx.notify();
                    }))
                    .on_drag(Lane(number), |_, _, _, cx| cx.new(|_| gpui::Empty))
                    .on_drop(cx.listener(move |this, from: &Lane, _, cx| {
                        this.move_lane(from.0, number);
                        cx.notify();
                    }))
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
                    .child(stack(bars))
                    .children(self.marker(count))
                    .child(self.input(count, Some(number), cx))
                    .children(
                        self.hover
                            .filter(|h| h.0 == number)
                            .and_then(|(_, at, up)| {
                                let r = slices.get(at).copied().flatten()?;
                                // The part under the pointer; above the bar, the total.
                                let mut height = 0.0;
                                let under = parts(r).into_iter().find(|p| {
                                    height += p.2 / top;
                                    f64::from(up) / 1000.0 <= height
                                });
                                let (name, v, dot) = match under {
                                    Some((app, v, _)) => (
                                        app.map_or_else(
                                            || follow.unwrap_or("Other apps").to_owned(),
                                            |i| apps[i].clone(),
                                        ),
                                        v,
                                        color(app),
                                    ),
                                    None => ("Total".to_owned(), value(r, metric), t.t3),
                                };
                                let shown = match metric {
                                    Metric::Cpu | Metric::Gpu => {
                                        super::widgets::regional(format!("{v:.1}%"))
                                    }
                                    _ => shown(metric, v),
                                };
                                let x = (at as f32 + 0.5) / count as f32;
                                Some(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .map(|el| {
                                            if x < 0.5 {
                                                el.left(relative(x))
                                            } else {
                                                el.right(relative(1.0 - x))
                                            }
                                        })
                                        .flex_rtl()
                                        .items_center()
                                        .gap(px(6.))
                                        .px(px(8.))
                                        .py(px(4.))
                                        .rounded(px(8.))
                                        .bg(t.solid)
                                        .border_1()
                                        .border_color(t.line)
                                        .child(div().size(px(9.)).rounded(px(2.)).bg(dot))
                                        .child(text(name, 12., t.t2))
                                        .child(strong(shown, 12., t.t1)),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn moment_panel(&self, slices: &[Option<&Record>], cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let picked_apps = chosen_apps(slices);
        let end = self.records.last().map_or(0, |r| r.time);
        // A picked slice with nothing in it says why.
        let empty = self
            .moment
            .filter(|m| slices.get(*m).is_some_and(Option::is_none));
        let picked = match self.moment {
            Some(m) => slices.get(m).copied().flatten(),
            None => slices.iter().rev().copied().flatten().next(),
        };
        let panel = card(&t)
            .w(px(268.))
            .flex_none()
            .h_full()
            .p(px(16.))
            .gap(px(8.))
            .overflow_hidden();
        if let Some(m) = empty {
            let (start, step) = self.slice_times(slices.len());
            let time = start + m as u64 * step + step / 2;
            return panel
                .child(strong("No record here", 17., t.t1))
                .child(text(
                    super::widgets::stamp(time, when::offset_at(time)),
                    12.,
                    t.t3,
                ))
                .child(text(self.gap_reason(time), 13., t.t2))
                .into_any_element();
        }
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
        let stamp = super::widgets::stamp(r.time, when::offset_at(r.time));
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
            .children(
                r.watts
                    .map(|w| line("Processor power".to_owned(), format!("{w:.0} W"))),
            )
            .children(r.peaks.map(|p| {
                line(
                    "Peak CPU, GPU".to_owned(),
                    format!("{:.0}%, {:.0}%", p.0, p.1),
                )
            }))
            .child(line("Energy in the range".to_owned(), {
                let (wh, worked_out) = self.energy();
                if worked_out {
                    super::widgets::regional(format!("about {wh:.1} Wh"))
                } else {
                    super::widgets::regional(format!("{wh:.1} Wh"))
                }
            }))
            .children(self.notes_near(r.time, slices.len()))
            .child(div().pt(px(10.)).child(strong(
                if self.range_view {
                    "Apps over the range, average CPU"
                } else {
                    "Busiest apps, CPU"
                },
                13.,
                t.acct,
            )))
            .child(self.segments(
                "panel-view",
                &["Moment", "Range"],
                usize::from(self.range_view),
                72.,
                true,
                |this, i| this.range_view = i == 1,
                cx,
            ))
            .child(text("Click one to follow it in the CPU graph.", 11.5, t.t3))
            .children({
                let apps: Vec<(String, f32, Option<Vec<f32>>)> = if self.range_view {
                    self.range_apps()
                        .into_iter()
                        .map(|(n, c, l)| (n, c, Some(l)))
                        .collect()
                } else {
                    r.top
                        .iter()
                        .map(|(n, c)| (n.to_string(), *c, None))
                        .collect()
                };
                apps.into_iter()
                    .enumerate()
                    .map(|(i, (name, cpu, trace))| {
                        let on = self.follow.as_ref() == Some(&name);
                        let chosen = name.clone();
                        let dot = picked_apps.iter().position(|a| a == &name).map(|i| {
                            div()
                                .size(px(9.))
                                .flex_none()
                                .rounded(px(2.))
                                .bg(t.apps()[i])
                        });
                        line(name, super::widgets::regional(format!("{cpu:.1}%")))
                            .items_center()
                            .children(dot)
                            .children(trace.map(|l| {
                                div()
                                    .w(px(56.))
                                    .h(px(16.))
                                    .flex_none()
                                    .child(spark(l, t.c3, t.acc, 0))
                            }))
                            .id(("follow", i))
                            .cursor_pointer()
                            .when(on, |el| el.bg(t.well))
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.follow = (!on).then(|| chosen.clone());
                                cx.notify();
                            }))
                    })
                    .collect::<Vec<_>>()
            })
            .into_any_element()
    }

    /// What happened around a moment.
    fn notes_near(&self, time: u64, count: usize) -> Vec<gpui::Div> {
        let t = self.theme;
        let (_, step) = self.slice_times(count);
        let near = step.max(60);
        self.notes
            .iter()
            .map(|n| (n.time, n.words.clone()))
            .chain(self.high_times())
            .filter(|(at, _)| at.abs_diff(time) <= near)
            .take(6)
            .map(|(at, words)| {
                div().child(text(
                    format!("{} {words}", super::widgets::clock(at, when::offset_at(at))),
                    12.,
                    t.acct,
                ))
            })
            .collect()
    }

    /// The apps over the whole range shown: each one's average and its line.
    fn range_apps(&self) -> Vec<(String, f32, Vec<f32>)> {
        const STEPS: usize = 24;
        let end = self.range_end();
        let start = end.saturating_sub(self.span.max(SHORTEST));
        let span = (end - start).max(1);
        let mut found: std::collections::HashMap<&str, (f32, [f32; STEPS])> = Default::default();
        let mut records = 0u32;
        for r in &self.records {
            if r.time <= start || r.time > end {
                continue;
            }
            records += 1;
            let step = ((r.time - start - 1) * STEPS as u64 / span) as usize;
            for (name, cpu) in &r.top {
                let app = found.entry(name).or_insert((0.0, [0.0; STEPS]));
                app.0 += cpu;
                let slot = &mut app.1[step.min(STEPS - 1)];
                *slot = slot.max(*cpu);
            }
        }
        let mut apps: Vec<(String, f32, Vec<f32>)> = found
            .into_iter()
            .map(|(name, (sum, line))| {
                let line = line.iter().map(|v| v / 100.0).collect();
                (name.to_owned(), sum / records.max(1) as f32, line)
            })
            .collect();
        apps.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        apps.truncate(20);
        apps
    }

    /// The energy the processor used over the range, in watt hours, and
    /// whether any of it had to be worked out from its use.
    fn energy(&self) -> (f64, bool) {
        let end = self.range_end();
        let start = end.saturating_sub(self.span.max(SHORTEST));
        // The maker's design power, else a common desktop figure.
        let design = self
            .machine
            .power_limits
            .and_then(|l| l.design.or(l.long))
            .unwrap_or(65.0);
        let (mut joules, mut worked_out) = (0.0f64, false);
        let mut last: Option<u64> = None;
        for r in &self.records {
            if r.time <= start || r.time > end {
                continue;
            }
            // A record stands for the time since the one before it.
            let seconds = last.map_or(EVERY, |l| (r.time - l).min(conn_core::history::MERGED));
            last = Some(r.time);
            let watts = r.watts.unwrap_or_else(|| {
                worked_out = true;
                design * (0.15 + 0.85 * r.cpu / 100.0)
            });
            joules += f64::from(watts) * seconds as f64;
        }
        (joules / 3600.0, worked_out)
    }

    /// Everything that was kept, small, with the part shown marked on it.
    fn overview_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        const STEPS: usize = 240;
        let t = self.theme;
        let first = self.records.first()?.time;
        let last = self.records.last()?.time;
        let all = last.saturating_sub(first).max(1);
        let mut line = [0.0f32; STEPS];
        for r in &self.records {
            let at = ((r.time - first) * (STEPS as u64 - 1) / all) as usize;
            line[at] = line[at].max(r.cpu / 100.0);
        }
        let end = self.range_end();
        let shown = self.span.min(all);
        let from = end.saturating_sub(shown).saturating_sub(first) as f32 / all as f32;
        let wide = (shown as f32 / all as f32).clamp(0.005, 1.0);
        let entity = cx.entity();
        // A click puts the middle of the part shown there.
        let click = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                let view = entity.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, _, _, cx| {
                    if e.button == MouseButton::Left && bounds.contains(&e.position) {
                        let x = f32::from(e.position.x - bounds.origin.x)
                            / f32::from(bounds.size.width).max(1.0);
                        view.update(cx, |this, cx| {
                            let time = first + (f64::from(x) * all as f64) as u64;
                            let end = (time + this.span / 2).min(last);
                            this.back = last - end;
                            this.moment = None;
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
        Some(
            div()
                .relative()
                .flex_none()
                .h(px(34.))
                .rounded(px(8.))
                .bg(t.well)
                .child(spark(line.to_vec(), t.c3, t.acc, 0))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(from.clamp(0.0, 1.0)))
                        .w(relative(wide))
                        .border_1()
                        .border_color(t.t1)
                        .rounded(px(4.)),
                )
                .child(click)
                .into_any_element(),
        )
    }

    /// How long history is kept, how much each record notes and where it is.
    fn history_settings(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let days = match self.settings.history_days {
            7 => 0,
            90 => 2,
            _ => 1,
        };
        let noted = match self.settings.history_top {
            40 => 1,
            conn_core::history::ALL => 2,
            _ => 0,
        };
        let most = match self.settings.history_mb {
            20 => 1,
            100 => 2,
            _ => 0,
        };
        card(&t)
            .flex_none()
            .row_rtl()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .py(px(10.))
            .child(text("Keep", 12.5, t.t3))
            .child(self.segments(
                "keep-days",
                &["7 days", "30 days", "90 days"],
                days,
                72.,
                true,
                |this, i| {
                    this.settings.history_days = [7, 0, 90][i.min(2)];
                    this.store_history();
                },
                cx,
            ))
            .child(text("Apps noted", 12.5, t.t3))
            .child(self.segments(
                "noted",
                &["20", "40", "All"],
                noted,
                48.,
                true,
                |this, i| {
                    this.settings.history_top = [0, 40, conn_core::history::ALL][i.min(2)];
                    this.store_history();
                },
                cx,
            ))
            .child(text("Size", 12.5, t.t3))
            .child(self.segments(
                "history-size",
                &["No limit", "20 MB", "100 MB"],
                most,
                72.,
                true,
                |this, i| {
                    this.settings.history_mb = [0, 20, 100][i.min(2)];
                    this.store_history();
                },
                cx,
            ))
            .child(
                button(&t, "history-folder", "folder", "Move folder", Look::Quiet)
                    .h(px(32.))
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.input = this.settings.history_folder.clone();
                        this.dialog = Some(Dialog::Words(Words::HistoryFolder));
                        cx.notify();
                    })),
            )
    }

    /// One square per hour of the last thirty days: the darker, the busier.
    fn heat_map(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let last = self.records.last().map_or(0, |r| r.time);
        let (today, _) = when::day_and_hour(last, when::offset_at(last));
        // Sum and count of CPU for each hour of each day, newest day first.
        let mut cells = vec![[(0.0f32, 0u32, 0u64); 24]; 30];
        for r in &self.records {
            let (day, hour) = when::day_and_hour(r.time, when::offset_at(r.time));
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
                    .on_press(cx.listener(move |this, _, _, cx| {
                        // The graphs of the hour that was clicked.
                        let last = this.records.last().map_or(0, |r| r.time);
                        this.back = last.saturating_sub(time);
                        this.range = 1;
                        this.span = RANGES[1].1;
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
                    super::widgets::day_name(today - row as i64),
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
                when::iso(r.time, when::offset_at(r.time)),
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
                this.span = RANGES[i].1;
                this.moment = None;
                this.heat = false;
            },
            cx,
        );
        let span = self.span;
        let heat = self.heat;
        let toolbar = div()
            .flex_rtl()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .child(ranges)
            .child(
                small("dates", "history", "Dates", false).on_press(cx.listener(
                    |this, _, _, cx| {
                        this.input.clear();
                        this.dialog = Some(Dialog::Words(Words::HistoryDates));
                        cx.notify();
                    },
                )),
            )
            .child(
                small("live", "bolt", "Live", self.back == 0).on_press(cx.listener(
                    |this, _, _, cx| {
                        this.back = 0;
                        this.moment = None;
                        cx.notify();
                    },
                )),
            )
            .child(div().flex_1());
        let chips = Metric::ALL.into_iter().enumerate().map(|(i, m)| {
            let on = self.lanes_off & (1 << i) == 0;
            small_chip(&t, i, m.name(), on).on_press(cx.listener(move |this, _, _, cx| {
                this.lanes_off ^= 1 << i;
                cx.notify();
            }))
        });
        let overlay = self.overlay;
        let options = self.history_options;
        let second =
            div()
                .flex_rtl()
                .flex_wrap()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .children(chips)
                .child(
                    small("overlay", "perf", "One graph", overlay).on_press(cx.listener(
                        move |this, _, _, cx| {
                            this.overlay = !overlay;
                            cx.notify();
                        },
                    )),
                )
                .child(div().flex_1())
                .when_some(self.follow.clone(), |el, name| {
                    let wanted = name.clone();
                    el.child(text(format!("Following {name}"), 12.5, t.acct))
                        .child(small("unfollow", "x", "Stop following", false).on_press(
                            cx.listener(|this, _, _, cx| {
                                this.follow = None;
                                cx.notify();
                            }),
                        ))
                        .child(
                            small("go-to", "processes", "Show in Processes", false).on_press(
                                cx.listener(move |this, _, _, cx| {
                                    this.go_to(&wanted);
                                    cx.notify();
                                }),
                            ),
                        )
                })
                .child(
                    small("history-options", "gear", "Options", options).on_press(cx.listener(
                        move |this, _, _, cx| {
                            this.history_options = !options;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    small("history-clear", "x_box", "Clear", false).on_press(cx.listener(
                        |this, _, _, cx| {
                            this.dialog = Some(Dialog::ClearHistory);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    small("heat", "layers", "Heat map", heat).on_press(cx.listener(
                        move |this, _, _, cx| {
                            this.heat = !heat;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    small("history-csv", "download", "Export CSV", false).on_press(cx.listener(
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
            let apps = chosen_apps(&slices);
            // One graph has a colour for each reading, so it names no apps.
            let legend = (!self.overlay).then(|| self.legend(&apps));
            let mut lanes: Vec<AnyElement> = if self.overlay {
                vec![self.overlaid(&slices, cx)]
            } else {
                self.lanes_shown()
                    .into_iter()
                    .map(|m| self.lane(m, &slices, &apps, cx))
                    .collect()
            };
            lanes.push(self.event_lane(slices.len(), cx).into_any_element());
            let panel = self.moment_panel(&slices, cx);
            let end = self.range_end();
            let start = end.saturating_sub(span);
            div()
                .flex_rtl()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(px(8.))
                .child(text(
                    format!(
                        "{} to {}. Click a graph for that moment, drag or arrows to move, \
                         scroll or + and - to zoom. Conn records only while it is open.",
                        super::widgets::stamp(start, when::offset_at(start)),
                        super::widgets::stamp(end, when::offset_at(end)),
                    ),
                    12.5,
                    t.t3,
                ))
                .children(legend)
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
        let overview = (!heat).then(|| self.overview_bar(cx)).flatten();
        div()
            .flex_rtl()
            .flex_col()
            .size_full()
            .gap(px(10.))
            .child(toolbar)
            .child(second)
            .when(options, |el| el.child(self.history_settings(cx)))
            .children(overview)
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_is_its_apps_and_the_rest_and_never_more() {
        let mut r = Record {
            ram: 100,
            ..Record::default()
        };
        r.by_app[1] = vec![("a".into(), 30.0), ("b".into(), 20.0)];
        let apps = ["a".to_owned()];
        assert_eq!(
            split(&r, Metric::Ram, &apps),
            [(Some(0), 30.0, 30.0), (None, 70.0, 70.0)]
        );
        r.ram = 15;
        assert_eq!(split(&r, Metric::Ram, &apps), [(Some(0), 30.0, 15.0)]);
        assert_eq!(chosen_apps(&[Some(&r)]), ["a", "b"]);
    }
}

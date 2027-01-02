//! The pieces every page is made of.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use gpui::{
    AnyElement, App, Bounds, ContentMask, Div, ElementId, FlexDirection, FontWeight, Hsla,
    IntoElement, ParentElement, PathBuilder, Pixels, Rgba, SharedString, Stateful, Styled, Window,
    canvas, div, fill, point, prelude::*, px, size, svg,
};

use super::lang::tr;
use super::theme::Theme;

pub fn icon(name: &str, side: f32, color: impl Into<Hsla>) -> AnyElement {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(px(side))
        .flex_none()
        .text_color(color.into())
        .into_any_element()
}

/// A frosted card.
/// Rows that run from the right in a language read that way.
pub trait Mirror: Styled + Sized {
    /// Like `flex`: a row, unless the element is already a column.
    fn flex_rtl(mut self) -> Self {
        let column = matches!(
            self.style().flex_direction,
            Some(FlexDirection::Column | FlexDirection::ColumnReverse)
        );
        if column || !super::lang::right_to_left() {
            self.flex()
        } else {
            self.flex().flex_row_reverse()
        }
    }

    /// Like `flex_row`, also turning a column into a row.
    fn row_rtl(self) -> Self {
        if super::lang::right_to_left() {
            self.flex_row_reverse()
        } else {
            self.flex_row()
        }
    }
}

impl<T: Styled> Mirror for T {}

pub fn card(t: &Theme) -> Div {
    div()
        .flex_rtl()
        .flex_col()
        .bg(t.glass)
        .border_1()
        .border_color(t.line)
        .rounded(px(22.))
}

pub fn text(value: impl Into<SharedString>, size: f32, color: Rgba) -> Div {
    let size = size * SCALE.load(Ordering::Relaxed) as f32 / 100.0;
    let value = tr(value.into());
    div()
        .text_size(px(size))
        .line_height(px((size * 1.35).round()))
        .text_color(color)
        .child(value)
}

pub fn strong(value: impl Into<SharedString>, size: f32, color: Rgba) -> Div {
    text(value, size, color).font_weight(FontWeight::SEMIBOLD)
}

/// A colour and the name that has it.
pub fn swatch(t: &Theme, name: impl Into<SharedString>, color: Rgba) -> Div {
    div()
        .flex_rtl()
        .items_center()
        .gap(px(6.))
        .child(div().size(px(10.)).rounded(px(3.)).bg(color))
        .child(text(name, 12., t.t2))
}

/// A square holding an icon.
pub fn tile(name: &str, side: f32, bg: impl Into<Hsla>, ink: impl Into<Hsla>) -> Div {
    div()
        .flex_rtl()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(side))
        .rounded(px((side * 0.3).round()))
        .bg(bg.into())
        .child(icon(name, (side * 0.56).round(), ink))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Quiet,
    Main,
    Danger,
}

/// A pill button with an icon.
pub fn button(
    t: &Theme,
    id: impl Into<ElementId>,
    icon_name: &str,
    label: impl Into<SharedString>,
    look: Look,
) -> Stateful<Div> {
    let (bg, ink, edge): (Hsla, Rgba, Hsla) = match look {
        Look::Quiet => (t.glass.into(), t.t1, t.line.into()),
        Look::Main => (t.acc.into(), t.accink, t.acc.into()),
        Look::Danger => (t.badbg.into(), t.t1, Theme::alpha(t.bad, 0.8)),
    };
    let hover: Hsla = match look {
        Look::Main => Theme::alpha(t.acc, 0.86),
        Look::Danger => Theme::alpha(t.bad, 0.3),
        Look::Quiet => Theme::alpha(t.t1, 0.12),
    };
    div()
        .id(id)
        .flex_rtl()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .h(px(42.))
        .px(px(18.))
        .rounded(px(21.))
        .bg(bg)
        .border_1()
        .border_color(edge)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(|s| s.opacity(0.75))
        .child(icon(icon_name, 17., ink))
        .child(strong(label, 14., ink))
}

/// An on or off switch; press it with `on_press`.
pub fn switch(t: &Theme, id: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_rtl()
        .flex_none()
        .items_center()
        .w(px(44.))
        .h(px(24.))
        .px(px(2.))
        .rounded(px(12.))
        .border_1()
        .border_color(t.line)
        .bg(if on { t.acc } else { t.well })
        .cursor_pointer()
        .when(on, |el| el.justify_end())
        .child(
            div()
                .size(px(18.))
                .rounded_full()
                .bg(if on { t.accink } else { t.t3 }),
        )
}

/// A filled line that fills its box. Each point is its age in seconds and a
/// value from 0 to 1; `span` seconds fill the width, the newest on the right.
pub fn area(
    points: Vec<(f32, f32)>,
    span: f32,
    under: impl Into<Hsla>,
    line: impl Into<Hsla>,
) -> impl IntoElement {
    let (under, line) = (under.into(), line.into());
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, _: &mut App| {
            paint_area(window, bounds, &points, span, under, Some(line));
        },
    )
    .size_full()
}

/// Evenly spaced values, `every` seconds apart, the last one `lag` old.
pub fn spaced(values: &[f32], every: f32, lag: f32) -> Vec<(f32, f32)> {
    let last = values.len().saturating_sub(1);
    values
        .iter()
        .enumerate()
        .map(|(i, v)| ((last - i) as f32 * every + lag, *v))
        .collect()
}

pub fn paint_area(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    points: &[(f32, f32)],
    span: f32,
    under: Hsla,
    line: Option<Hsla>,
) {
    if points.len() < 2 || bounds.size.width <= px(0.) {
        return;
    }
    let right = bounds.origin.x + bounds.size.width;
    let bottom = bounds.origin.y + bounds.size.height;
    let at = |age: f32, value: f32| {
        point(
            right - bounds.size.width * (age / span),
            bottom - (bounds.size.height - px(2.)) * value.clamp(0.0, 1.0) - px(1.),
        )
    };
    // One point older than the box is kept, so the line runs off the left edge.
    let first = points
        .iter()
        .rposition(|(age, _)| *age >= span)
        .unwrap_or(0);
    let shown = &points[first..];
    // Held level up to the right edge when the next reading is late.
    let (age, newest) = shown[shown.len() - 1];
    let end = at(age, newest);
    let late = end.x < right;
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let start = at(shown[0].0, shown[0].1);
        let mut body = PathBuilder::fill();
        body.move_to(point(start.x, bottom));
        for &(age, value) in shown {
            body.line_to(at(age, value));
        }
        if late {
            body.line_to(at(0.0, newest));
        }
        body.line_to(point(end.x.max(right), bottom));
        body.close();
        if let Ok(path) = body.build() {
            window.paint_path(path, under);
        }
        let Some(line) = line else {
            return;
        };
        let mut stroke = PathBuilder::stroke(px(1.6));
        stroke.move_to(start);
        for &(age, value) in &shown[1..] {
            stroke.line_to(at(age, value));
        }
        if late {
            stroke.line_to(at(0.0, newest));
        }
        if let Ok(path) = stroke.build() {
            window.paint_path(path, line);
        }
    });
}

/// Bars that fill their box. The newest `bright` bars use the accent.
pub fn spark(values: Vec<f32>, quiet: Rgba, accent: Rgba, bright: usize) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, _: &mut App| {
            let count = values.len().max(1) as f32;
            let step = bounds.size.width / count;
            for (i, v) in values.iter().enumerate() {
                let h = (bounds.size.height * v.clamp(0.0, 1.0)).max(px(3.));
                let origin = point(
                    bounds.origin.x + step * i as f32,
                    bounds.origin.y + bounds.size.height - h,
                );
                let color = if i + bright >= values.len() {
                    accent
                } else {
                    quiet
                };
                window.paint_quad(
                    fill(Bounds::new(origin, size(step - px(2.), h)), color).corner_radii(px(2.)),
                );
            }
        },
    )
    .size_full()
}

/// Bars made of parts, each a colour and a share of the height, from the bottom.
pub fn stack(bars: Vec<Vec<(Rgba, f32)>>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, _: &mut App| {
            let step = bounds.size.width / bars.len().max(1) as f32;
            for (i, parts) in bars.iter().enumerate() {
                let x = bounds.origin.x + step * i as f32;
                let mut y = bounds.origin.y + bounds.size.height;
                for (n, (color, share)) in parts.iter().enumerate() {
                    let last = n + 1 == parts.len();
                    let mut h = bounds.size.height * share.clamp(0.0, 1.0);
                    // A bar is never so low that it cannot be seen.
                    if parts.len() == 1 {
                        h = h.max(px(3.));
                    }
                    y -= h;
                    let round = if last { px(2.) } else { px(0.) };
                    window.paint_quad(
                        fill(Bounds::new(point(x, y), size(step - px(2.), h)), *color)
                            .corner_radii(gpui::Corners {
                                top_left: round,
                                top_right: round,
                                ..Default::default()
                            }),
                    );
                }
            }
        },
    )
    .size_full()
}

/// How sizes are written, chosen in Settings.
static DECIMAL: AtomicBool = AtomicBool::new(false);
static BITS: AtomicBool = AtomicBool::new(false);
static IEC: AtomicBool = AtomicBool::new(false);
static SCALE: AtomicU32 = AtomicU32::new(100);

pub fn set_text_size(percent: u32) {
    let percent = if percent == 0 { 100 } else { percent };
    SCALE.store(percent.clamp(80, 130), Ordering::Relaxed);
}

pub fn set_units(decimal: bool, bits: bool, iec: bool) {
    IEC.store(iec && !decimal, Ordering::Relaxed);
    DECIMAL.store(decimal, Ordering::Relaxed);
    BITS.store(bits, Ordering::Relaxed);
}

static COMMA: AtomicBool = AtomicBool::new(false);

/// Write numbers with the region's decimal mark.
pub fn set_comma(on: bool) {
    COMMA.store(on, Ordering::Relaxed);
}

/// A shown number with the region's decimal mark.
pub fn regional(number: String) -> String {
    if COMMA.load(Ordering::Relaxed) {
        number.replace('.', ",")
    } else {
        number
    }
}

/// Date and time the region's way, or `plain` where Windows cannot say.
fn moment(
    time: u64,
    offset: i64,
    plain: fn(u64, i64) -> String,
) -> (Option<(String, String)>, String) {
    #[cfg(windows)]
    let regional = crate::sys::regional(&conn_core::when::iso(time, offset));
    #[cfg(not(windows))]
    let regional = None;
    (regional, plain(time, offset))
}

/// The date and time of a moment.
pub fn stamp(time: u64, offset: i64) -> String {
    let (own, plain) = moment(time, offset, conn_core::when::stamp);
    own.map_or(plain, |(date, clock)| format!("{date} {clock}"))
}

/// The time of day of a moment.
pub fn clock(time: u64, offset: i64) -> String {
    let (own, plain) = moment(time, offset, conn_core::when::clock);
    own.map_or(plain, |(_, clock)| clock)
}

/// The date of a day counted from 1970.
pub fn day_name(day: i64) -> String {
    let noon = u64::try_from(day * 86_400 + 43_200).unwrap_or(0);
    let (own, _) = moment(noon, 0, conn_core::when::clock);
    own.map_or_else(|| conn_core::when::day_name(day), |(date, _)| date)
}

pub fn gigabytes(bytes: u64) -> String {
    let (giga, mega) = if DECIMAL.load(Ordering::Relaxed) {
        (1e9, 1e6)
    } else {
        ((1u64 << 30) as f64, (1u64 << 20) as f64)
    };
    let gb = bytes as f64 / giga;
    let (large, small) = if IEC.load(Ordering::Relaxed) {
        ("GiB", "MiB")
    } else {
        ("GB", "MB")
    };
    if gb >= 1.0 {
        regional(format!("{gb:.1} {large}"))
    } else {
        format!("{:.0} {small}", bytes as f64 / mega)
    }
}

/// Bytes each second.
pub fn rate(bytes: u64) -> (String, &'static str) {
    scaled(bytes as f64, "MB/s", "KB/s")
}

/// A network speed, in bytes or bits as chosen.
pub fn net_rate(bytes: u64) -> (String, &'static str) {
    if BITS.load(Ordering::Relaxed) {
        scaled(bytes as f64 * 8.0, "Mbit/s", "kbit/s")
    } else {
        rate(bytes)
    }
}

fn scaled(per_second: f64, big: &'static str, small: &'static str) -> (String, &'static str) {
    let mega = per_second / 1_000_000.0;
    if mega >= 10.0 {
        (format!("{mega:.0}"), big)
    } else if mega >= 0.1 {
        (regional(format!("{mega:.1}")), big)
    } else {
        (format!("{:.0}", per_second / 1000.0), small)
    }
}

/// A thing to press, by mouse, finger or keyboard: Tab reaches it, Enter and
/// Space press it, and a ring shows where the keys are.
pub trait Press: gpui::StatefulInteractiveElement + Sized {
    fn on_press(
        self,
        pressed: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.ringed().on_click(pressed)
    }

    /// Tab reaches it and a ring shows where the keys are.
    fn ringed(self) -> Self {
        self.tab_index(0).focus_visible(|style| {
            style.shadow(vec![gpui::BoxShadow {
                color: gpui::rgb(0x00ff_a54a).into(),
                offset: gpui::point(gpui::px(0.), gpui::px(0.)),
                blur_radius: gpui::px(0.),
                spread_radius: gpui::px(2.),
                // Inside the edge, so a see through button shows a ring,
                // not a filled shape.
                inset: true,
            }])
        })
    }
}

impl<T: gpui::StatefulInteractiveElement> Press for T {}

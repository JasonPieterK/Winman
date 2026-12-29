//! The pieces every page is made of.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{
    AnyElement, App, Bounds, Div, ElementId, FontWeight, Hsla, IntoElement, ParentElement, Pixels,
    Rgba, SharedString, Stateful, Styled, canvas, div, fill, point, prelude::*, px, size, svg,
};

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
pub fn card(t: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .bg(t.glass)
        .border_1()
        .border_color(t.line)
        .rounded(px(22.))
}

pub fn text(value: impl Into<SharedString>, size: f32, color: Rgba) -> Div {
    div()
        .text_size(px(size))
        .line_height(px((size * 1.35).round()))
        .text_color(color)
        .child(value.into())
}

pub fn strong(value: impl Into<SharedString>, size: f32, color: Rgba) -> Div {
    text(value, size, color).font_weight(FontWeight::SEMIBOLD)
}

/// A square holding an icon.
pub fn tile(name: &str, side: f32, bg: impl Into<Hsla>, ink: impl Into<Hsla>) -> Div {
    div()
        .flex()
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
        .flex()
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

/// How sizes are written, chosen in Settings.
static DECIMAL: AtomicBool = AtomicBool::new(false);
static BITS: AtomicBool = AtomicBool::new(false);

pub fn set_units(decimal: bool, bits: bool) {
    DECIMAL.store(decimal, Ordering::Relaxed);
    BITS.store(bits, Ordering::Relaxed);
}

pub fn gigabytes(bytes: u64) -> String {
    let (giga, mega) = if DECIMAL.load(Ordering::Relaxed) {
        (1e9, 1e6)
    } else {
        ((1u64 << 30) as f64, (1u64 << 20) as f64)
    };
    let gb = bytes as f64 / giga;
    if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{:.0} MB", bytes as f64 / mega)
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
        (format!("{mega:.1}"), big)
    } else {
        (format!("{:.0}", per_second / 1000.0), small)
    }
}

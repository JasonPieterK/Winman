//! The levers for one app. Nothing here is a preset: you set each value.

use super::widgets::Mirror as _;
use conn_core::limits::{
    CPU_FLOOR, FPS_FLOOR, FPS_TOP, GPU_CAP_FLOOR, GPU_CAP_TOP, GPU_PRIORITIES, OTHERS_CPU_FLOOR,
    PRIORITIES, RAM_FLOOR, UPLOAD_FLOOR,
};
use conn_core::{Kind, Limits};
use gpui::{
    AnimationExt as _, AnyElement, App, Bounds, Context, DispatchPhase, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Rgba,
    SharedString, Styled, Window, anchored, canvas, deferred, div, prelude::*, px,
};

use super::theme::{self, Theme};
use super::widgets::{
    Look, Press as _, area, button, card, gigabytes, icon, net_rate, spaced, strong, switch, text,
};
use super::{Conn, Dialog, Lever, Menu, OTHERS};
use crate::worker::Command;

const TRACK: f32 = 120.0;
const KNOB: f32 = 30.0;
const UPLOAD_TOP: f64 = 100_000_000.0;
/// What "Keep in RAM" offers, in MB.
const KEPT: [u64; 5] = [0, 256, 1024, 2048, 4096];
const MB: u64 = 1024 * 1024;
/// Where the smallest memory cap sits on the shared RAM scale; under it is
/// only "keep nothing".
const RAM_LOW: f32 = 0.1;

/// One choice of a floating list: its words, whether it is the chosen one,
/// and what it does.
pub(super) type Choice = (&'static str, bool, Box<dyn Fn(&mut Conn)>);

/// Memory on the shared scale, which doubles in equal steps.
fn ram_place(bytes: u64, top: u64) -> f32 {
    let share = (bytes.max(RAM_FLOOR) as f64 / RAM_FLOOR as f64).ln()
        / (top as f64 / RAM_FLOOR as f64).ln();
    (RAM_LOW + share as f32 * (1.0 - RAM_LOW)).min(1.0)
}

/// The memory at a place on that scale, in 64 MB steps.
fn ram_at(at: f32, top: u64) -> u64 {
    let share = f64::from(((at - RAM_LOW) / (1.0 - RAM_LOW)).clamp(0.0, 1.0));
    let bytes = RAM_FLOOR as f64 * (top as f64 / RAM_FLOOR as f64).powf(share);
    ((bytes / (64 * MB) as f64).round() as u64).max(1) * 64 * MB
}

/// The GPU limit at a place on its lever, in 1% steps.
fn gpu_percent(at: f32) -> Option<u32> {
    let percent = GPU_CAP_FLOOR as f32 + at * (100 - GPU_CAP_FLOOR) as f32;
    (at < 0.995).then(|| (percent.round() as u32).min(GPU_CAP_TOP))
}

/// One key press on the GPU limit: 1%, with no cap above the top.
fn gpu_step(cap: Option<u32>, up: bool) -> Option<u32> {
    match (cap, up) {
        (None, true) => None,
        (None, false) => Some(GPU_CAP_TOP),
        (Some(c), true) => (c < GPU_CAP_TOP).then(|| c + 1),
        (Some(c), false) => Some(c.saturating_sub(1).max(GPU_CAP_FLOOR)),
    }
}

/// The card's steps run from full, at the far end, to the slowest.
fn card_index(at: f32, count: usize) -> usize {
    ((1.0 - at.clamp(0.0, 1.0)) * count.saturating_sub(1) as f32).round() as usize
}

fn card_place(index: usize, count: usize) -> f32 {
    1.0 - index as f32 / count.saturating_sub(1).max(1) as f32
}

impl Conn {
    fn ram_top(&self) -> u64 {
        self.reading.ram_total.max(RAM_FLOOR * 2)
    }

    /// Where the knob sits for these limits, 0 at the bottom.
    fn position(&self, lever: Lever, l: &Limits) -> f32 {
        let top = self.ram_top();
        let ram = |v: Option<u64>| v.map_or(1.0, |b| ram_place(b, top));
        match lever {
            Lever::Cpu => (l.cpu as f32 - 1.0) / 99.0,
            Lever::RamKeep => l.ram_keep.map_or(0.0, |b| ram_place(b, top)),
            Lever::RamLoaded => ram(l.ram_loaded),
            Lever::RamTotal => ram(l.ram_total),
            Lever::Frames => l.fps.map_or(1.0, |f| {
                (f - FPS_FLOOR) as f32 / (FPS_TOP - FPS_FLOOR) as f32
            }),
            Lever::Gpu => l.gpu_cap.map_or(1.0, |c| {
                (c.saturating_sub(GPU_CAP_FLOOR)) as f32 / (100 - GPU_CAP_FLOOR) as f32
            }),
            Lever::Upload => l.upload.map_or(1.0, |u| {
                let floor = UPLOAD_FLOOR as f64;
                ((u as f64 / floor).ln() / (UPLOAD_TOP / floor).ln()) as f32
            }),
            // The card is not part of an app's limits.
            Lever::CardPower | Lever::CardClock => 1.0,
        }
        .clamp(0.0, 1.0)
    }

    /// The limits with one lever moved. The very top means no cap.
    fn moved(&self, lever: Lever, at: f32, mut l: Limits, floor: u32) -> Limits {
        let at = at.clamp(0.0, 1.0);
        let off = at >= 0.995;
        let top = self.ram_top();
        match lever {
            Lever::Cpu => l.cpu = ((1.0 + at * 99.0).round() as u32).max(floor),
            Lever::RamKeep => {
                let far = |mb: u64| {
                    let place = if mb == 0 {
                        0.0
                    } else {
                        ram_place(mb * MB, top)
                    };
                    (place - at).abs()
                };
                let mb = KEPT.into_iter().min_by(|a, b| far(*a).total_cmp(&far(*b)));
                l.ram_keep = mb.filter(|mb| *mb > 0).map(|mb| mb * MB);
            }
            Lever::RamLoaded => l.ram_loaded = (!off).then(|| ram_at(at, top)),
            Lever::RamTotal => l.ram_total = (!off).then(|| ram_at(at, top)),
            Lever::Frames => {
                let fps = FPS_FLOOR as f32 + at * (FPS_TOP - FPS_FLOOR) as f32;
                l.fps = (!off).then(|| (fps / 5.0).round() as u32 * 5);
            }
            Lever::Gpu => l.gpu_cap = gpu_percent(at),
            Lever::Upload => {
                let floor = UPLOAD_FLOOR as f64;
                let bytes = floor * (UPLOAD_TOP / floor).powf(f64::from(at));
                l.upload = (!off).then_some(bytes as u64);
            }
            Lever::CardPower | Lever::CardClock => {}
        }
        l
    }

    /// The limits after one key press on a lever.
    fn stepped(&self, lever: Lever, up: bool, mut l: Limits, floor: u32) -> Limits {
        let top = self.ram_top();
        // shortcut: each press on a RAM cap asks for a yes, as a drag does.
        let ram = |v: Option<u64>| match (v, up) {
            (None, true) => None,
            (None, false) => Some(top / (256 * MB) * 256 * MB),
            (Some(b), true) => Some(b + 256 * MB).filter(|b| *b < top),
            (Some(b), false) => Some(b.saturating_sub(256 * MB).max(RAM_FLOOR)),
        };
        match lever {
            Lever::Cpu => {
                l.cpu = if up {
                    (l.cpu + 1).min(100)
                } else {
                    l.cpu.saturating_sub(1).max(floor)
                };
            }
            Lever::Gpu => l.gpu_cap = gpu_step(l.gpu_cap, up),
            Lever::RamKeep => {
                let mb = l.ram_keep.map_or(0, |b| b / MB);
                let next = if up {
                    KEPT.into_iter().find(|k| *k > mb).unwrap_or(mb)
                } else {
                    KEPT.into_iter().rev().find(|k| *k < mb).unwrap_or(0)
                };
                l.ram_keep = (next > 0).then(|| next * MB);
            }
            Lever::RamLoaded => l.ram_loaded = ram(l.ram_loaded),
            Lever::RamTotal => l.ram_total = ram(l.ram_total),
            Lever::Frames => {
                l.fps = match (l.fps, up) {
                    (None, true) => None,
                    (None, false) => Some(FPS_TOP - 5),
                    (Some(f), true) => Some(f + 5).filter(|f| *f < FPS_TOP),
                    (Some(f), false) => Some(f.saturating_sub(5).max(FPS_FLOOR)),
                };
            }
            Lever::Upload => {
                let next = match (l.upload, up) {
                    (None, true) => None,
                    (None, false) => Some(UPLOAD_TOP / 1.25),
                    (Some(u), true) => Some(u as f64 * 1.25),
                    (Some(u), false) => Some(u as f64 / 1.25),
                };
                l.upload = next
                    .filter(|u| *u < UPLOAD_TOP)
                    .map(|u| (u as u64).max(UPLOAD_FLOOR));
            }
            Lever::CardPower | Lever::CardClock => {}
        }
        l
    }

    /// Where a lever of the whole card stands, and how many steps it has.
    fn card_count(&self, lever: Lever) -> (usize, usize) {
        if lever == Lever::CardPower {
            self.card_power.map_or((0, 0), |c| {
                let steps = c.steps();
                let at = steps.iter().position(|(_, mw)| *mw == c.now);
                (at.unwrap_or(0), steps.len())
            })
        } else {
            self.card_clock.map_or((0, 0), |c| {
                let steps = c.steps();
                let at = steps.iter().position(|mhz| *mhz == c.lower);
                (at.unwrap_or(0), steps.len())
            })
        }
    }

    fn set_card(&mut self, lever: Lever, index: usize) {
        if index == self.card_count(lever).0 {
            return;
        }
        if lever == Lever::CardPower {
            let step = self.card_power.and_then(|c| c.steps().get(index).copied());
            if let Some((percent, mw)) = step {
                self.send(Command::GpuPower((percent < 100).then_some(mw)));
                self.note("Changed the graphics power limit");
            }
        } else if let Some(mhz) = self.card_clock.and_then(|c| c.steps().get(index).copied()) {
            self.send(Command::GpuClock((mhz > 0).then_some(mhz)));
            self.note("Changed the graphics clock limit");
        }
    }

    /// A lever let go at a place.
    fn release(&mut self, lever: Lever, key: &str, at: f32, floor: u32) {
        if matches!(lever, Lever::CardPower | Lever::CardClock) {
            self.set_card(lever, card_index(at, self.card_count(lever).1));
        } else {
            let next = self.moved(lever, at, self.limits(key), floor);
            self.propose(key, next);
        }
    }

    /// Takes the pointer over a lever. `flat` levers run sideways.
    fn pointer(
        &self,
        lever: Lever,
        key: &str,
        enabled: bool,
        flat: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let floor = if key == OTHERS {
            OTHERS_CPU_FLOOR
        } else {
            CPU_FLOOR
        };
        let entity = cx.entity();
        let key_owned = key.to_owned();
        canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                if !enabled {
                    return;
                }
                let fraction = move |p: Point<Pixels>| {
                    let (gone, length) = if !flat {
                        let up = bounds.origin.y + bounds.size.height - px(KNOB / 2.) - p.y;
                        (up, bounds.size.height)
                    } else if super::lang::right_to_left() {
                        let along = bounds.origin.x + bounds.size.width - px(KNOB / 2.) - p.x;
                        (along, bounds.size.width)
                    } else {
                        (p.x - bounds.origin.x - px(KNOB / 2.), bounds.size.width)
                    };
                    (gone / (length - px(KNOB))).clamp(0.0, 1.0)
                };
                let view = entity.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble
                        && e.button == MouseButton::Left
                        && bounds.contains(&e.position)
                    {
                        view.update(cx, |this, cx| {
                            this.drag = Some((lever, fraction(e.position)));
                            cx.notify();
                        });
                    }
                });
                let view = entity.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, _, _, cx| {
                    view.update(cx, |this, cx| {
                        if matches!(this.drag, Some((l, _)) if l == lever) {
                            this.drag = Some((lever, fraction(e.position)));
                            cx.notify();
                        }
                    });
                });
                let view = entity.clone();
                let key = key_owned.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some((l, at)) = this.drag
                            && l == lever
                        {
                            this.drag = None;
                            this.release(lever, &key, at, floor);
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn lever_value(&self, lever: Lever, l: &Limits) -> String {
        let none = || "No cap".to_owned();
        match lever {
            Lever::Cpu if l.cpu >= 100 => none(),
            Lever::Cpu => format!("{}%", l.cpu),
            Lever::RamKeep => l.ram_keep.map_or_else(|| "Off".to_owned(), gigabytes),
            Lever::CardPower | Lever::CardClock => String::new(),
            Lever::RamLoaded => l.ram_loaded.map_or_else(none, gigabytes),
            Lever::RamTotal => l.ram_total.map_or_else(none, gigabytes),
            Lever::Frames => l.fps.map_or_else(none, |f| format!("{f} fps")),
            Lever::Gpu => l.gpu_cap.map_or_else(none, |c| format!("{c}%")),
            Lever::Upload => l.upload.map_or_else(none, |u| {
                let (v, unit) = net_rate(u);
                format!("{v} {unit}")
            }),
        }
    }

    fn badge(&self, level: &'static str) -> AnyElement {
        let t = self.theme;
        let (name, ink): (&str, Rgba) = match level {
            "Danger" => ("flame", t.bad),
            "Caution" => ("alert", t.acct),
            _ => ("shield", t.ok),
        };
        div()
            .flex_rtl()
            .items_center()
            .gap(px(4.))
            .h(px(20.))
            .px(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(ink)
            .child(icon(name, 11., ink))
            .child(strong(level, 11., ink))
            .into_any_element()
    }

    /// The limits as they would be where the pointer holds the lever.
    fn shown(&self, lever: Lever, key: &str) -> Limits {
        let floor = if key == OTHERS {
            OTHERS_CPU_FLOOR
        } else {
            CPU_FLOOR
        };
        match self.drag {
            Some((l, at)) if l == lever => self.moved(lever, at, self.limits(key), floor),
            _ => self.limits(key),
        }
    }

    /// The part of a lever that moves: drag it, or Tab to it and use arrows.
    fn track(
        &self,
        lever: Lever,
        key: &str,
        glyph: &'static str,
        enabled: bool,
        width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        let at = self.position(lever, &self.shown(lever, key));
        // With no cap the lever looks off: no fill, a hollow knob.
        let off = if lever == Lever::RamKeep {
            at < 0.01
        } else {
            at >= 0.995
        };
        let clear = Theme::alpha(t.t1, 0.0);
        let dragging = matches!(self.drag, Some((l, _)) if l == lever);
        let filled = div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .rounded(px(24.))
            .bg(if off { clear } else { t.acc.into() })
            .flex_rtl()
            .justify_center()
            .child(
                div()
                    .mt(px(5.))
                    .size(px(KNOB - 8.))
                    .flex_rtl()
                    .items_center()
                    .justify_center()
                    .when(off, |el| {
                        el.rounded_full()
                            .border_2()
                            .border_color(t.line)
                            .bg(t.solid)
                    })
                    .child(icon(glyph, 17., if off { t.t3 } else { t.accink })),
            );
        let height = move |v: f32| px(KNOB + v * (TRACK - KNOB - 6.));
        // Under the pointer it follows at once; otherwise it glides to its place.
        let filled: AnyElement = if dragging {
            filled.h(height(at)).into_any_element()
        } else {
            let id = SharedString::from(format!("lever-{}-{key}", lever as usize));
            filled
                .with_spring(id, theme::glide().to(at), move |el, v| el.h(height(v)))
                .into_any_element()
        };
        let owned = key.to_owned();
        div()
            .id(("track", lever as usize))
            .relative()
            .w(px(width))
            .h(px(TRACK))
            .p(px(3.))
            .rounded(px(28.))
            .when(enabled, |el| {
                el.cursor_pointer().ringed().on_key_down(cx.listener(
                    move |this, event: &KeyDownEvent, _, cx| {
                        let up = match event.keystroke.key.as_str() {
                            "up" | "right" => true,
                            "down" | "left" => false,
                            _ => return,
                        };
                        let floor = if owned == OTHERS {
                            OTHERS_CPU_FLOOR
                        } else {
                            CPU_FLOOR
                        };
                        let next = this.stepped(lever, up, this.limits(&owned), floor);
                        this.propose(&owned, next);
                        cx.stop_propagation();
                        cx.notify();
                    },
                ))
            })
            .child(div().relative().size_full().child(filled))
            .child(self.pointer(lever, key, enabled, false, cx))
    }

    fn lever(&self, lever: Lever, key: &str, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (name, glyph, level, note) = match lever {
            Lever::Cpu => (
                "CPU limit",
                "cpu",
                "Caution",
                "Share of the whole PC. Low values stutter.",
            ),
            Lever::Frames => (
                "Frame cap",
                "film",
                "Caution",
                "NVIDIA only. Restart the app after.",
            ),
            Lever::Gpu => (
                "GPU limit",
                "gpu",
                "Caution",
                "Pauses the app in short bursts. It stutters.",
            ),
            _ => (
                "Upload cap",
                "upload",
                "Safe",
                "Only connections opened after you set it.",
            ),
        };
        let shown = self.shown(lever, key);
        let off = self.position(lever, &shown) >= 0.995;

        div()
            .flex_rtl()
            .flex_col()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .when(!enabled, |el| el.opacity(0.4))
            .child(
                div()
                    .flex_rtl()
                    .items_center()
                    .gap(px(7.))
                    .child(icon(glyph, 15., t.acct))
                    .child(strong(name, 13.5, t.t1)),
            )
            .child(strong(
                self.lever_value(lever, &shown),
                22.,
                if off { t.t3 } else { t.t1 },
            ))
            .child(self.badge(level))
            .child(
                self.track(lever, key, glyph, enabled, 56., cx)
                    .bg(t.well)
                    .border_1()
                    .border_color(t.line),
            )
            .child(
                text(note, 11.5, t.t3)
                    .max_w(px(140.))
                    // Centred lines of right to left words land outside.
                    .when(!super::lang::right_to_left(), |el| el.text_center()),
            )
            .into_any_element()
    }

    /// One lever for memory, with a handle for what is kept, what may stay
    /// loaded and what may be reserved, all on one scale.
    fn ram_lever(&self, key: &str, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        const LANE: f32 = 64.0;
        let t = self.theme;
        let mut handles = vec![
            (Lever::RamKeep, "Keep in RAM", "Taken from other apps."),
            (Lever::RamLoaded, "In use", "Whole app. It gets slower."),
            (
                Lever::RamTotal,
                "Total",
                "Whole app stops growing. It can crash.",
            ),
        ];
        // Keeping is for one app only.
        if key == OTHERS {
            handles.remove(0);
        }
        let cell = || {
            div()
                .w(px(LANE))
                .flex_none()
                .flex_rtl()
                .flex_col()
                .items_center()
        };
        let mut values = div().flex_rtl();
        let mut lanes = div()
            .flex_rtl()
            .rounded(px(28.))
            .bg(t.well)
            .border_1()
            .border_color(t.line);
        let mut notes = div().flex_rtl().flex_col().w(px(210.)).gap(px(2.));
        for (lever, name, note) in handles {
            let shown = self.shown(lever, key);
            let value = self.lever_value(lever, &shown);
            let off = value == "No cap" || value == "Off";
            values = values.child(
                cell()
                    .child(strong(value, 13.5, if off { t.t3 } else { t.t1 }))
                    .child(text(name, 11., t.t2)),
            );
            lanes = lanes.child(self.track(lever, key, "ram", enabled, LANE, cx));
            let words = format!(
                "{}: {}",
                super::lang::tr(name.into()),
                super::lang::tr(note.into())
            );
            notes = notes.child(text(words, 11., t.t3));
        }
        div()
            .flex_rtl()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(4.))
            .when(!enabled, |el| el.opacity(0.4))
            .child(
                div()
                    .flex_rtl()
                    .items_center()
                    .gap(px(7.))
                    .child(icon("ram", 15., t.acct))
                    .child(strong("RAM", 13.5, t.t1))
                    .child(self.badge("Danger")),
            )
            .child(values)
            .child(lanes)
            .child(notes)
            .into_any_element()
    }

    /// A row of choices with a highlight that glides between them.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn segments(
        &self,
        id: &'static str,
        labels: &[&'static str],
        current: usize,
        width: f32,
        enabled: bool,
        choose: impl Fn(&mut Conn, usize) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let highlight = div()
            .absolute()
            .top(px(3.))
            .bottom(px(3.))
            .w(px(width))
            .rounded(px(17.))
            .bg(t.pill)
            .with_spring(id, theme::glide().to(current as f32), move |el, v| {
                // The choices run from the right in a language read that way.
                if super::lang::right_to_left() {
                    el.right(px(3. + v * width))
                } else {
                    el.left(px(3. + v * width))
                }
            });
        let items = labels.iter().enumerate().map(|(i, label)| {
            let choose = choose.clone();
            let ink = if i == current {
                t.pill_ink
            } else if *label == "Realtime" {
                t.bad
            } else {
                t.t2
            };
            div()
                .id((id, i))
                .w(px(width))
                .h_full()
                .flex_rtl()
                .items_center()
                .justify_center()
                .child(strong(*label, 12.5, ink))
                .when(enabled, |el| {
                    el.cursor_pointer()
                        .on_press(cx.listener(move |this, _, _, cx| {
                            choose(this, i);
                            cx.notify();
                        }))
                })
        });
        div()
            .relative()
            .flex_rtl()
            .flex_none()
            .h(px(36.))
            .p(px(3.))
            .rounded(px(18.))
            .bg(t.well)
            .when(!enabled, |el| el.opacity(0.4))
            .child(highlight)
            .children(items)
            .into_any_element()
    }

    /// A lever lying down, for the limits of the whole graphics card.
    fn card_lever(&self, lever: Lever, cx: &mut Context<Self>) -> AnyElement {
        const WIDE: f32 = 220.0;
        let t = self.theme;
        let (now, count) = self.card_count(lever);
        let index = match self.drag {
            Some((l, at)) if l == lever => card_index(at, count),
            _ => now,
        };
        let (glyph, name, value) = if lever == Lever::CardPower {
            let percent = self
                .card_power
                .and_then(|c| c.steps().get(index).map(|s| s.0))
                .unwrap_or(100);
            let value = if percent >= 100 {
                "Full".to_owned()
            } else {
                format!("{percent}%")
            };
            ("plug", "Card power", value)
        } else {
            let mhz = self
                .card_clock
                .and_then(|c| c.steps().get(index).copied())
                .unwrap_or(0);
            let value = if mhz == 0 {
                "Full".to_owned()
            } else {
                format!("-{mhz}")
            };
            ("gauge", "Card clock MHz", value)
        };
        let x = px(card_place(index, count) * (WIDE - KNOB) + 3.);
        let knob = div()
            .absolute()
            .top(px(3.))
            .size(px(KNOB - 6.))
            .rounded_full()
            .bg(t.acc);
        let knob = if super::lang::right_to_left() {
            knob.right(x)
        } else {
            knob.left(x)
        };
        let well = div()
            .id(("track", lever as usize))
            .relative()
            .flex_none()
            .w(px(WIDE))
            .h(px(KNOB))
            .rounded(px(KNOB / 2.))
            .bg(t.well)
            .cursor_pointer()
            .ringed()
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let rtl = super::lang::right_to_left();
                let up = match event.keystroke.key.as_str() {
                    "up" => true,
                    "down" => false,
                    "right" => !rtl,
                    "left" => rtl,
                    _ => return,
                };
                let (now, count) = this.card_count(lever);
                let next = if up {
                    now.saturating_sub(1)
                } else {
                    (now + 1).min(count.saturating_sub(1))
                };
                this.set_card(lever, next);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(knob)
            .child(self.pointer(lever, "", true, true, cx));
        div()
            .flex_rtl()
            .items_center()
            .gap(px(10.))
            .child(icon(glyph, 15., t.acct))
            .child(strong(name, 13.5, t.t1).w(px(108.)).flex_none())
            .child(well)
            .child(strong(value, 13.5, t.t1).w(px(44.)).flex_none())
            .into_any_element()
    }

    /// Limits of the whole graphics card, which every app shares.
    fn card_group(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let mut levers = Vec::new();
        if self.card_power.is_some() {
            levers.push(self.card_lever(Lever::CardPower, cx));
        }
        if self.card_clock.is_some() {
            levers.push(self.card_lever(Lever::CardClock, cx));
        }
        (!levers.is_empty()).then(|| {
            card(&t)
                .flex_none()
                .p(px(14.))
                .gap(px(8.))
                .child(strong("Whole card, every app", 13.5, t.t2))
                .child(div().flex_rtl().flex_wrap().gap(px(14.)).children(levers))
                .into_any_element()
        })
    }

    /// A short list that floats where it is put. A press outside or Esc closes
    /// it, and Tab stays inside it.
    pub(super) fn popup(&self, choices: Vec<Choice>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let rows = choices
            .into_iter()
            .enumerate()
            .map(|(i, (words, on, choose))| {
                let ink = if words == "Realtime" { t.bad } else { t.t1 };
                div()
                    .id(("choice", i))
                    .flex_rtl()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .hover(|s| s.bg(Theme::alpha(t.t1, 0.1)))
                    .child(
                        div()
                            .w(px(14.))
                            .children(on.then(|| icon("check", 14., t.acct))),
                    )
                    .child(text(words, 13., ink))
                    .on_press(cx.listener(move |this, _, window, cx| {
                        this.menu = None;
                        window.focus(&this.focus, cx);
                        choose(this);
                        cx.notify();
                    }))
            });
        let list = div()
            .id("menu")
            .track_focus(&self.dialog_focus)
            .occlude()
            .flex_rtl()
            .flex_col()
            .min_w(px(180.))
            .p(px(5.))
            .rounded(px(14.))
            .bg(t.solid)
            .border_1()
            .border_color(t.line)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(rows);
        deferred(anchored().snap_to_window().child(list)).into_any_element()
    }

    /// A named dropdown.
    #[allow(clippy::too_many_arguments)]
    fn pick(
        &self,
        id: &'static str,
        name: &'static str,
        labels: &[&'static str],
        current: usize,
        enabled: bool,
        choose: impl Fn(&mut Conn, usize) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let value = labels.get(current).copied().unwrap_or("");
        let list = (enabled && self.menu == Some(Menu::Pick(id))).then(|| {
            let choices = labels
                .iter()
                .enumerate()
                .map(|(i, words)| {
                    let choose = choose.clone();
                    let act: Box<dyn Fn(&mut Conn)> = Box::new(move |this| choose(this, i));
                    (*words, i == current, act)
                })
                .collect();
            self.popup(choices, cx)
        });
        let shown = div()
            .id(id)
            .flex_rtl()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .h(px(32.))
            .px(px(12.))
            .rounded(px(16.))
            .bg(t.well)
            .border_1()
            .border_color(t.line)
            .child(strong(
                value,
                12.5,
                if value == "Realtime" { t.bad } else { t.t1 },
            ))
            .child(icon("down", 12., t.t3))
            .when(enabled, |el| {
                el.cursor_pointer()
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.menu = Some(Menu::Pick(id));
                        cx.notify();
                    }))
            });
        div()
            .flex_rtl()
            .flex_col()
            .flex_none()
            .min_w(px(116.))
            .gap(px(4.))
            .when(!enabled, |el| el.opacity(0.4))
            .child(text(name, 12., t.t3))
            .child(shown)
            .children(list)
    }

    fn switches(&self, key: &str, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let l = self.limits(key);
        let owned = key.to_owned();
        let set = move |change: fn(&mut Limits, usize)| {
            let key = owned.clone();
            move |this: &mut Conn, i: usize| {
                let mut next = this.limits(&key);
                change(&mut next, i);
                this.propose(&key, next);
            }
        };
        let priorities: &[&'static str] = if key == OTHERS {
            &PRIORITIES[..5]
        } else {
            &PRIORITIES
        };

        let cores = self.cores.min(64);
        let all = if cores >= 64 {
            u64::MAX
        } else {
            (1u64 << cores) - 1
        };
        let mask = if l.cores == 0 { all } else { l.cores };
        let chips: Vec<_> = (0..cores)
            .map(|core| {
                let on = mask & (1 << core) != 0;
                let key = key.to_owned();
                div()
                    .id(("core", core))
                    .flex_rtl()
                    .items_center()
                    .justify_center()
                    .size(px(if cores > 16 { 24. } else { 30. }))
                    .rounded(px(8.))
                    .bg(if on {
                        gpui::Hsla::from(t.acc)
                    } else {
                        gpui::Hsla::from(t.well)
                    })
                    .child(strong(
                        core.to_string(),
                        11.5,
                        if on { t.accink } else { t.t2 },
                    ))
                    .when(enabled, |el| {
                        el.cursor_pointer()
                            .on_press(cx.listener(move |this, _, _, cx| {
                                let mut next = this.limits(&key);
                                let now = if next.cores == 0 { all } else { next.cores };
                                let flipped = now ^ (1 << core);
                                // An app needs at least one core.
                                if flipped != 0 {
                                    next.cores = flipped;
                                    this.propose(&key, next);
                                    cx.notify();
                                }
                            }))
                    })
            })
            .collect();

        // Whole groups at a press.
        let threads = cores;
        let slow: u64 = self
            .machine
            .efficient
            .iter()
            .take(threads)
            .enumerate()
            .filter(|(_, e)| **e)
            .fold(0, |mask, (i, _)| mask | (1 << i));
        let mut wanted: Vec<(&'static str, u64)> = vec![("All", all)];
        if cores > 1 {
            wanted.push(("First half", all >> (cores - cores / 2)));
            wanted.push(("Last half", all & !(all >> (cores / 2))));
        }
        if self.machine.cores * 2 == threads {
            wanted.push(("One per core", all & 0x5555_5555_5555_5555));
        }
        if slow != 0 && slow != all {
            wanted.push(("Performance cores", all & !slow));
            wanted.push(("Efficiency cores", slow));
        }
        let groups: Vec<_> = wanted
            .into_iter()
            .enumerate()
            .map(|(i, (name, set_to))| {
                let key = key.to_owned();
                let on = mask == set_to;
                div()
                    .id(("core-group", i))
                    .flex_rtl()
                    .items_center()
                    .h(px(26.))
                    .px(px(10.))
                    .rounded(px(13.))
                    .border_1()
                    .border_color(if on { t.acc } else { t.line })
                    .child(text(name, 12., if on { t.t1 } else { t.t3 }))
                    .when(enabled, |el| {
                        el.cursor_pointer()
                            .on_press(cx.listener(move |this, _, _, cx| {
                                let mut next = this.limits(&key);
                                next.cores = if set_to == all { 0 } else { set_to };
                                this.propose(&key, next);
                                cx.notify();
                            }))
                    })
            })
            .collect();

        // A protected game can be measured too: only the others are changed.
        let checkable = key != OTHERS && self.reading.gpu.is_some() && self.app(key).is_some();
        let owned_key = key.to_owned();

        // Sample apps have no file, so a made-up path stands in for one.
        let file = self.app(key).and_then(|a| match &a.exe {
            Some(exe) => Some(exe.to_string_lossy().into_owned()),
            None => self.demo.then(|| format!("demo\\{key}")),
        });
        let card_pick = file.filter(|_| self.cards > 1).map(|path| {
            let now = self
                .card_choices
                .get(&path.to_lowercase())
                .copied()
                .unwrap_or(0);
            self.pick(
                "gpu-card",
                "Graphics card",
                &["Windows decides", "Power saving", "High performance"],
                now,
                enabled,
                move |this, i| {
                    this.send(Command::GpuChoice {
                        path: path.clone(),
                        choice: i,
                    });
                    this.note("Changed which graphics card a program uses");
                },
                cx,
            )
            .child(text("Restart the app after.", 11., t.t3))
        });

        let picks = div()
            .flex_rtl()
            .flex_wrap()
            .items_start()
            .gap(px(12.))
            .child(self.pick(
                "priority",
                "CPU priority",
                priorities,
                l.priority,
                enabled,
                set(|l, i| l.priority = i),
                cx,
            ))
            .child(
                self.pick(
                    "gpu-priority",
                    "GPU priority",
                    &GPU_PRIORITIES,
                    l.gpu,
                    enabled,
                    set(|l, i| l.gpu = i),
                    cx,
                )
                .child(text("Order on a busy card.", 11., t.t3)),
            )
            .child(self.pick(
                "ram-priority",
                "RAM priority",
                &["Low", "Normal"],
                usize::from(!l.ram_low),
                enabled,
                set(|l, i| l.ram_low = i == 0),
                cx,
            ))
            .child(self.pick(
                "disk-priority",
                "Disk priority",
                &["Low", "Normal"],
                usize::from(!l.disk_low),
                enabled,
                set(|l, i| l.disk_low = i == 0),
                cx,
            ))
            .children(card_pick)
            .when(checkable, |el| {
                el.child(
                    button(&t, "game-check", "gauge", "Check in your game", Look::Quiet)
                        .mt(px(20.))
                        .h(px(32.))
                        .px(px(12.))
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.dialog = Some(Dialog::GameCheck {
                                key: owned_key.clone(),
                            });
                            cx.notify();
                        })),
                )
            });

        let flip_key = key.to_owned();
        let toggle = switch(&t, "efficiency", l.efficiency).when(enabled, |el| {
            el.on_press(cx.listener(move |this, _, _, cx| {
                let mut next = this.limits(&flip_key);
                next.efficiency = !next.efficiency;
                this.propose(&flip_key, next);
                cx.notify();
            }))
        });

        let open = self.cores_open;
        let chosen = if mask == all {
            super::lang::tr("All".into()).to_string()
        } else {
            format!("{}/{cores}", mask.count_ones())
        };
        let cores_chip = div()
            .id("cores-chip")
            .flex_rtl()
            .items_center()
            .gap(px(8.))
            .h(px(30.))
            .px(px(12.))
            .rounded(px(15.))
            .border_1()
            .border_color(if mask == all { t.line } else { t.acc })
            .cursor_pointer()
            .child(icon("cores", 14., t.acct))
            .child(strong(
                format!("{}: {chosen}", super::lang::tr("Cores".into())),
                12.5,
                t.t1,
            ))
            .child(icon("down", 12., t.t3))
            .on_press(cx.listener(|this, _, _, cx| {
                this.cores_open = !this.cores_open;
                cx.notify();
            }));

        card(&t)
            .flex_none()
            .p(px(14.))
            .gap(px(10.))
            .child(picks)
            .child(
                div()
                    .flex_rtl()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .when(!enabled, |el| el.opacity(0.4))
                    .child(icon("leaf", 15., t.acct))
                    .child(strong("Efficiency", 13.5, t.t1))
                    .child(toggle)
                    .child(text("Slower cores, less power", 12.5, t.t3))
                    .child(div().flex_1())
                    .child(cores_chip),
            )
            .when(open, |el| {
                el.child(
                    div()
                        .flex_rtl()
                        .flex_wrap()
                        .gap(px(5.))
                        .when(!enabled, |el| el.opacity(0.4))
                        .children(chips)
                        .child(
                            div()
                                .w_full()
                                .flex_rtl()
                                .flex_wrap()
                                .gap(px(6.))
                                .children(groups),
                        ),
                )
            })
            .child(text(
                "CPU priority, efficiency, cores and disk priority use standard Windows calls. Your tests did not cover them.",
                11.5,
                t.t3,
            ))
            .into_any_element()
    }

    fn app_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let mut entries: Vec<(String, String, String)> = self
            .choosable()
            .into_iter()
            .map(|a| {
                let summary = self.limits(&a.key).summary();
                let sub = if a.kind == Kind::Game && self.locked(a) {
                    "Protected game".to_owned()
                } else if summary.is_empty() {
                    "Neutral".to_owned()
                } else {
                    summary
                };
                (a.key.clone(), a.name.clone(), sub)
            })
            .collect();
        // Changed apps stay on top, so they are easy to find.
        entries.sort_by_key(|(key, _, _)| !self.wanted.contains_key(key));
        let others = self.limits(OTHERS).summary();
        entries.insert(
            0,
            (
                OTHERS.to_owned(),
                "All other apps".to_owned(),
                if others.is_empty() {
                    "Neutral".to_owned()
                } else {
                    others
                },
            ),
        );
        let rows = entries
            .into_iter()
            .enumerate()
            .map(|(i, (key, name, sub))| {
                let on = key == self.selected;
                div()
                    .id(("pick", i))
                    .flex_rtl()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(56.))
                    .px(px(10.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(if on {
                        gpui::Hsla::from(t.acc)
                    } else {
                        gpui::transparent_black()
                    })
                    .when(on, |el| el.bg(t.well))
                    .cursor_pointer()
                    .hover(|s| s.bg(Theme::alpha(t.t1, 0.07)))
                    .child(self.app_tile(&key, 34.))
                    .child(
                        div()
                            .flex_rtl()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(strong(name, 13.5, t.t1).truncate())
                            .child(text(sub, 12., t.t3).truncate()),
                    )
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.selected.clone_from(&key);
                        cx.notify();
                    }))
            });
        card(&t)
            .id("app-list")
            .w(px(228.))
            .flex_none()
            .h_full()
            .p(px(8.))
            .gap(px(4.))
            .overflow_y_scroll()
            .children(rows)
            .into_any_element()
    }

    fn side(&self, key: &str) -> AnyElement {
        let t = self.theme;
        let history = self.app_history.get(key);
        let mini = |name: &'static str, glyph: &'static str, value: String, line: Vec<f32>| {
            card(&t)
                .flex_none()
                .h(px(112.))
                .p(px(14.))
                .gap(px(8.))
                .child(
                    div()
                        .flex_rtl()
                        .items_center()
                        .gap(px(8.))
                        .child(icon(glyph, 16., t.acct))
                        .child(strong(name, 13.5, t.t2).flex_1())
                        .child(strong(value, 21., t.t1)),
                )
                .child(div().flex_1().min_h_0().child(area(
                    spaced(&line, 1.0, self.glide()),
                    29.0,
                    Theme::alpha(t.acc, 0.18),
                    t.acc,
                )))
        };
        let mut column = div()
            .flex_rtl()
            .flex_col()
            .flex_none()
            .w(px(232.))
            .h_full()
            .gap(px(12.));
        if let Some(app) = self.app(key) {
            let ram_top = history
                .map_or(1, |h| h.iter().map(|p| p.2).max().unwrap_or(1))
                .max(1) as f32;
            let series = |f: &dyn Fn(&(f32, f32, u64)) -> f32| {
                history.map_or_else(Vec::new, |h| h.iter().map(f).collect())
            };
            // Small shares still need to show a shape.
            let top = |f: &dyn Fn(&(f32, f32, u64)) -> f32| {
                history.map_or(0.0, |h| h.iter().map(f).fold(0.0, f32::max)) * 1.2
            };
            let cpu_top = top(&|p| p.0).max(10.0);
            let gpu_top = top(&|p| p.1).max(10.0);
            column = column
                .child(mini(
                    "CPU",
                    "cpu",
                    format!("{:.0}%", app.cpu),
                    series(&|p| p.0 / cpu_top),
                ))
                .child(mini(
                    "GPU",
                    "gpu",
                    app.gpu
                        .map_or_else(|| "n/a".to_owned(), |g| format!("{g:.0}%")),
                    series(&|p| p.1 / gpu_top),
                ))
                .child(mini(
                    "RAM",
                    "ram",
                    gigabytes(app.ram),
                    series(&|p| p.2 as f32 / ram_top * 0.85),
                ));
        }
        let cannot = [
            (
                "gpu",
                "GPU: Windows has no share to set. Conn holds one by pausing the app.",
            ),
            ("plug", "Power supply: software cannot split it."),
            ("layers", "NPU and GPU memory: no control per app."),
            ("gauge", "No overclocking. Default power is the top."),
        ];
        column
            .child(
                card(&t)
                    .flex_1()
                    .min_h_0()
                    .p(px(14.))
                    .gap(px(8.))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_rtl()
                            .items_center()
                            .gap(px(8.))
                            .child(icon("lock", 15., t.t1))
                            .child(strong("What no app can do", 13.5, t.t1)),
                    )
                    .children(cannot.into_iter().map(|(glyph, words)| {
                        div()
                            .flex_rtl()
                            .gap(px(8.))
                            .pt(px(7.))
                            .border_t_1()
                            .border_color(t.line)
                            .child(icon(glyph, 14., t.acct))
                            .child(text(words, 12., t.t2).flex_1().min_w_0())
                    })),
            )
            .into_any_element()
    }

    /// Ordinary programs, other than the chosen ones, that use the graphics
    /// card now and have a window to close.
    fn gpu_users(&self) -> Vec<(String, Vec<u32>)> {
        self.apps
            .iter()
            .filter(|a| {
                a.kind == Kind::App
                    && !self.wanted.contains_key(&a.key)
                    && !self.chosen.contains(&a.key)
                    && a.gpu.is_some_and(|g| g >= 1.0)
            })
            .filter_map(|a| {
                let pids: Vec<u32> = a
                    .procs
                    .iter()
                    .map(|p| p.pid)
                    .filter(|pid| {
                        self.demo || self.info.get(pid).is_some_and(|i| !i.windows.is_empty())
                    })
                    .collect();
                (!pids.is_empty()).then(|| (a.name.clone(), pids))
            })
            .collect()
    }

    pub(super) fn controls(&mut self, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let key = self.selected.clone();
        let app = self.app(&key);
        let is_others = key == OTHERS;
        let kind = app.map_or(Kind::App, |a| a.kind);
        let overridden = app.is_some_and(|a| self.overridden(a));
        let enabled = is_others || app.is_some_and(|a| !self.locked(a));
        let name = self.name_of(&key);
        let detail = match app {
            Some(a) if a.procs.len() == 1 => "1 process".to_owned(),
            Some(a) => format!("{} processes", a.procs.len()),
            None if is_others => "One set of limits, put on each other app".to_owned(),
            None => "Not running".to_owned(),
        };
        let paused = self.limits(&key).paused;
        let pause_key = key.clone();
        let close_key = key.clone();
        let give_key = key.clone();
        let reset_key = key.clone();

        let mut header = card(&t)
            .flex_none()
            .row_rtl()
            .items_center()
            .gap(px(12.))
            .h(px(76.))
            .px(px(16.))
            .child(self.app_tile(&key, 46.))
            .child(
                div()
                    .flex_rtl()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(strong(name, 21., t.t1).truncate())
                    .child(text(detail, 12.5, t.t3).truncate()),
            );
        if self.wanted.contains_key(&key) {
            header = header.child(
                button(&t, "reset", "undo", "Neutral", Look::Quiet).on_press(cx.listener(
                    move |this, _, _, cx| {
                        this.propose(&reset_key, Limits::default());
                        cx.notify();
                    },
                )),
            );
        }
        if is_others {
            header = header.child(
                button(&t, "close-gpu", "gpu", "Close GPU apps", Look::Quiet).on_press(
                    cx.listener(|this, _, _, cx| {
                        let apps = this.gpu_users();
                        if apps.is_empty() {
                            this.notice =
                                Some("No other program is using the graphics card.".to_owned());
                        } else {
                            this.dialog = Some(Dialog::CloseGpu(apps));
                        }
                        cx.notify();
                    }),
                ),
            );
        }
        if !is_others && app.is_some() {
            if enabled {
                // A protected game is never paused.
                header = header
                    .children((!overridden).then(|| {
                        button(
                            &t,
                            "pause",
                            if paused { "play" } else { "pause" },
                            if paused { "Resume" } else { "Pause" },
                            Look::Quiet,
                        )
                        .on_press(cx.listener(move |this, _, _, cx| {
                            let mut next = this.limits(&pause_key);
                            next.paused = !next.paused;
                            this.propose(&pause_key, next);
                            cx.notify();
                        }))
                    }))
                    .child(
                        button(&t, "close", "x_box", "Close app", Look::Quiet).on_press(
                            cx.listener(move |this, _, _, cx| {
                                this.ask_close(&close_key);
                                cx.notify();
                            }),
                        ),
                    );
            }
            if enabled || kind == Kind::Game {
                header = header.child(
                    button(&t, "give-all", "bolt", "Give all", Look::Main).on_press(cx.listener(
                        move |this, _, _, cx| {
                            this.ask_give_all(&give_key);
                            cx.notify();
                        },
                    )),
                );
            }
        }

        let warning = if !enabled && app.is_some() {
            Some(("lock", kind.why_locked()))
        } else if overridden {
            Some((
                "alert",
                "Anti-cheat ignored: your account can be banned. No pause or GPU limit.",
            ))
        } else if key == "hd-player.exe" {
            Some((
                "alert",
                "Not checked: if BlueStacks runs on Hyper-V, the CPU limit may not reach it.",
            ))
        } else if is_others {
            Some((
                "alert",
                "These limits reach each ordinary app, one by one, except the chosen one.",
            ))
        } else {
            None
        };

        let mut center = div()
            .id("levers")
            .flex_rtl()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(9.))
            .overflow_y_scroll()
            .child(header);
        let strip = if enabled {
            self.saved_strip(&key, cx)
        } else {
            None
        };
        center = center.children(strip);
        // With a control set, a running app can be asked whether it helped.
        if !is_others && app.is_some() && !self.wanted.is_empty() && self.check.is_none() {
            let asked = key.clone();
            center = center.child(
                div()
                    .flex_rtl()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(36.))
                    .pl(px(16.))
                    .pr(px(4.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(t.line)
                    .bg(t.well)
                    .child(icon("gauge", 16., t.acct))
                    .child(
                        text("Did your controls help its frames?", 13., t.t2)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        button(&t, "fps-check", "play", "Check FPS", Look::Quiet)
                            .h(px(32.))
                            .px(px(12.))
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.dialog = Some(Dialog::FpsCheck { key: asked.clone() });
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some((glyph, words)) = warning {
            center = center.child(
                div()
                    .flex_rtl()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(40.))
                    .px(px(16.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(t.acc)
                    .bg(t.well)
                    .child(icon(glyph, 17., t.acct))
                    .child(text(words, 13., t.t1).flex_1().min_w_0().truncate())
                    .children((kind == Kind::Game).then(|| {
                        let asked = key.clone();
                        let words = if overridden {
                            "Stop ignoring"
                        } else {
                            "Ignore anti-cheat"
                        };
                        button(&t, "anti-cheat", "shield", words, Look::Quiet)
                            .flex_none()
                            .h(px(30.))
                            .px(px(12.))
                            .on_press(cx.listener(move |this, _, _, cx| {
                                if overridden {
                                    this.respect_anti_cheat(&asked);
                                } else {
                                    this.dialog =
                                        Some(Dialog::IgnoreAntiCheat { key: asked.clone() });
                                }
                                cx.notify();
                            }))
                    })),
            );
        }
        for words in self.blocked.get(&key).into_iter().flatten() {
            center = center.child(
                div()
                    .flex_rtl()
                    .flex_none()
                    .items_start()
                    .gap(px(10.))
                    .py(px(10.))
                    .px(px(16.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(t.bad)
                    .bg(t.badbg)
                    .child(icon("lock", 17., t.bad))
                    .child(text(words.clone(), 13., t.t1).flex_1().min_w_0()),
            );
        }
        // Whether each graphics limit took, as Windows and NVIDIA report it.
        for (took, words) in self.gpu_status.get(&key).into_iter().flatten() {
            let (ink, fill, glyph) = if *took {
                (t.acct, t.well, "check")
            } else {
                (t.bad, t.badbg, "alert")
            };
            center = center.child(
                div()
                    .flex_rtl()
                    .flex_none()
                    .items_start()
                    .gap(px(10.))
                    .py(px(10.))
                    .px(px(16.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(ink)
                    .bg(fill)
                    .child(icon(glyph, 17., ink))
                    .child(text(words.clone(), 13., t.t1).flex_1().min_w_0()),
            );
        }
        let mut levers = [Lever::Cpu, Lever::Gpu, Lever::Frames, Lever::Upload]
            .map(|l| {
                // A frame cap is set per program file, so it has no shared form.
                let on = enabled
                && !(is_others && l == Lever::Frames)
                // A protected game is never paused, which this limit does.
                && !(kind == Kind::Game && l == Lever::Gpu);
                self.lever(l, &key, on, cx)
            })
            .into_iter()
            .collect::<Vec<_>>();
        levers.insert(2, self.ram_lever(&key, enabled, cx));
        center = center
            .child(
                card(&t)
                    .flex_none()
                    .row_rtl()
                    .items_start()
                    .py(px(16.))
                    .px(px(8.))
                    .children(levers),
            )
            .children(self.card_group(cx))
            .child(self.switches(&key, enabled, cx));

        div()
            .flex_rtl()
            .size_full()
            .gap(px(12.))
            .child(self.app_list(cx))
            .child(center)
            // A narrow window keeps the levers and drops the small graphs.
            .when(width >= px(1360.), |el| el.child(self.side(&key)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gpu_limit_moves_in_single_percents() {
        for percent in GPU_CAP_FLOOR..=GPU_CAP_TOP {
            let at = (percent - GPU_CAP_FLOOR) as f32 / (100 - GPU_CAP_FLOOR) as f32;
            assert_eq!(gpu_percent(at), Some(percent));
        }
        assert_eq!(gpu_percent(1.0), None);
        assert_eq!(gpu_step(Some(50), true), Some(51));
        assert_eq!(gpu_step(Some(50), false), Some(49));
        assert_eq!(gpu_step(Some(95), true), None);
        assert_eq!(gpu_step(None, false), Some(95));
        assert_eq!(gpu_step(Some(10), false), Some(10));
    }

    #[test]
    fn levers_land_on_their_steps() {
        let top = 32 << 30;
        assert_eq!(ram_at(ram_place(1 << 30, top), top), 1 << 30);
        assert_eq!(ram_at(0.0, top), RAM_FLOOR);
        assert_eq!(card_index(card_place(2, 6), 6), 2);
        assert_eq!(card_index(1.0, 5), 0);
    }
}

//! The taskbar monitor: a strip of live readings that sits on the taskbar, one
//! for each screen that has one. Windows offers no place for it, so it is a
//! small window kept exactly over the bar.

use super::widgets::Mirror as _;
use std::time::Duration;

use gpui::{
    App, AppContext, Bounds, Context, Div, Entity, IntoElement, ParentElement, Render, Styled,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions, div,
    prelude::*, px, size,
};

use super::theme::Theme;
use super::widgets::{area, icon, net_rate, strong, text};
use super::{Conn, Metric, font_of};

/// The five looks, as named in Settings and in the settings file.
pub const STYLES: [&str; 5] = ["Numbers", "Icons", "Bars", "Graphs", "Two rows"];

const HEIGHT: f32 = 40.0;
const COMPACT: f32 = 30.0;

fn height(small: bool) -> f32 {
    if small { COMPACT } else { HEIGHT }
}

fn width(style: &str) -> f32 {
    match style {
        "Bars" => 150.0,
        "Graphs" => 300.0,
        "Two rows" => 206.0,
        "Icons" => 250.0,
        _ => 290.0,
    }
}

pub struct Strip {
    main: Entity<Conn>,
    #[cfg_attr(not(windows), allow(dead_code))]
    bar: usize,
}

/// One reading: its name, how full it is from 0 to 1, and the words for it.
struct Reading {
    metric: Metric,
    name: &'static str,
    share: f32,
    words: String,
}

fn readings(main: &Conn) -> Vec<Reading> {
    let r = &main.reading;
    let ram = r.ram as f32 / r.ram_total.max(1) as f32;
    let now = |metric: Metric| main.trace(metric).last().map(|p| p.1);
    let digits = usize::from(main.settings.strip_decimals);
    let cpu = now(Metric::Cpu).unwrap_or(r.cpu / 100.0);
    let gpu = now(Metric::Gpu).unwrap_or(r.gpu.unwrap_or(0.0) / 100.0);
    let mut list = vec![Reading {
        metric: Metric::Cpu,
        name: "CPU",
        share: cpu,
        words: format!("{:.digits$}%", cpu * 100.0),
    }];
    if r.gpu.is_some() {
        list.push(Reading {
            metric: Metric::Gpu,
            name: "GPU",
            share: gpu,
            words: format!("{:.digits$}%", gpu * 100.0),
        });
    }
    list.push(Reading {
        metric: Metric::Ram,
        name: "RAM",
        share: ram,
        words: format!("{:.digits$}%", ram * 100.0),
    });
    let (value, unit) = net_rate(r.net);
    list.push(Reading {
        metric: Metric::Net,
        name: "Net",
        share: now(Metric::Net).unwrap_or(0.0),
        words: format!("{value} {unit}"),
    });
    let off = &main.settings.strip_off;
    list.retain(|r| !off.split(',').any(|n| n == r.name));
    list
}

/// The taskbar monitor's own colour for its words.
fn ink(main: &Conn) -> gpui::Rgba {
    match main.settings.strip_ink {
        1 => gpui::rgb(0x00ff_ffff),
        2 => gpui::rgb(0x0052_d68a),
        3 => gpui::rgb(0x005a_b0ff),
        _ if main.settings.strip_accent => main.theme.acct,
        _ => main.theme.t1,
    }
}

fn pair(t: &Theme, ink: gpui::Rgba, r: &Reading) -> Div {
    div()
        .flex_rtl()
        .items_baseline()
        .gap(px(4.))
        .child(text(r.name, 10.5, t.t3))
        .child(strong(r.words.clone(), 12., ink))
}

/// The readings as the chosen look draws them; also the preview in Settings.
pub(super) fn body(main: &Conn) -> Div {
    let t = main.theme;
    let style = main.settings.strip.clone();
    let mut list = readings(main);
    // Past the most that may show, the rest are only counted.
    let most = main.settings.strip_max as usize;
    let over = if most > 0 {
        list.len().saturating_sub(most)
    } else {
        0
    };
    list.truncate(list.len() - over);
    let ink = ink(main);
    let body = div()
        .flex_rtl()
        .items_center()
        .justify_between()
        .size_full();
    let body = match style.as_str() {
        "Icons" => body.children(list.iter().map(|r| {
            div()
                .flex_rtl()
                .items_center()
                .gap(px(4.))
                .child(icon(r.metric.icon(), 13., t.acct))
                .child(strong(r.words.clone(), 12., ink))
        })),
        "Bars" => body.children(list.iter().map(|r| {
            div()
                .flex_rtl()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .child(
                    div()
                        .flex_rtl()
                        .flex_col()
                        .justify_end()
                        .w(px(10.))
                        .h(px(22.))
                        .rounded(px(3.))
                        .bg(t.well)
                        .child(
                            div()
                                .w_full()
                                .h(px(22. * r.share.clamp(0.0, 1.0)))
                                .rounded(px(3.))
                                .bg(t.acc),
                        ),
                )
                .child(text(r.name, 9., t.t3))
        })),
        "Graphs" => body.gap(px(8.)).children(list.iter().map(|r| {
            div()
                .flex_rtl()
                .flex_col()
                .flex_1()
                .child(pair(&t, ink, r))
                .child(div().h(px(18.)).child(area(
                    main.trace(r.metric),
                    20.0,
                    Theme::alpha(t.acc, 0.22),
                    t.acc,
                )))
        })),
        "Two rows" => body.flex_wrap().children(
            list.iter()
                .map(|r| pair(&t, ink, r).w(px(86.)).justify_between()),
        ),
        _ => body.children(list.iter().map(|r| pair(&t, ink, r))),
    };
    body.when(over > 0, |el| el.child(text(format!("+{over}"), 11., t.t3)))
}

/// How wide and high the chosen look is.
pub(super) fn extent(main: &Conn) -> (f32, f32) {
    (
        width(&main.settings.strip),
        height(main.settings.strip_small),
    )
}

impl Render for Strip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = self.main.read(cx);
        let t = main.theme;
        let ink = ink(main);
        let panel = main.settings.tray_panel;
        let owner = self.main.clone();
        div()
            .id("strip")
            .flex_rtl()
            .size_full()
            .px(px(10.))
            .py(px(2.))
            .bg(t.solid)
            .font_family(font_of(&main.settings))
            .text_color(ink)
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                if panel {
                    owner.update(cx, |this, cx| this.open_panel(cx));
                } else {
                    #[cfg(windows)]
                    crate::sys::show_window();
                }
            })
            .child(body(main))
    }
}

/// How many taskbars there are to sit on.
fn bars() -> usize {
    #[cfg(windows)]
    {
        crate::sys::taskbars().len()
    }
    #[cfg(not(windows))]
    {
        1
    }
}

/// Open the strips the settings ask for, closing any that are open.
pub fn apply(main: Entity<Conn>, cx: &mut App) {
    let old = main.update(cx, |this, _| std::mem::take(&mut this.strips));
    for window in old {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    let settings = &main.read(cx).settings;
    let style = settings.strip.clone();
    let high = height(settings.strip_small);
    let count = if settings.strip_every {
        bars()
    } else {
        bars().min(1)
    };
    if !STYLES.contains(&style.as_str()) {
        return;
    }
    let wanted = size(px(width(&style)), px(high));
    for bar in 0..count {
        // The bottom of the main screen, until it is moved onto the bar.
        let bounds = cx.primary_display().map_or_else(
            || Bounds::centered(None, wanted, cx),
            |d| {
                let screen = d.bounds();
                Bounds {
                    origin: screen.origin
                        + gpui::point(
                            screen.size.width - wanted.width - px(200.),
                            screen.size.height - wanted.height,
                        ),
                    size: wanted,
                }
            },
        );
        let owner = main.clone();
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(format!("Conn taskbar {bar}").into()),
                    appears_transparent: true,
                    ..TitlebarOptions::default()
                }),
                kind: WindowKind::PopUp,
                focus: false,
                is_resizable: false,
                is_movable: false,
                ..WindowOptions::default()
            },
            move |_, cx| {
                cx.new(|cx: &mut Context<Strip>| {
                    cx.observe(&owner, |_, _, cx| cx.notify()).detach();
                    // Put back on the bar whenever Windows moves or covers it.
                    cx.spawn(async move |this, cx| {
                        loop {
                            let placed = this.update(cx, |this: &mut Strip, cx| this.place(cx));
                            if placed.is_err() {
                                break;
                            }
                            cx.background_executor()
                                .timer(Duration::from_millis(400))
                                .await;
                        }
                    })
                    .detach();
                    Strip { main: owner, bar }
                })
            },
        );
        let main = main.clone();
        cx.spawn(async move |cx| {
            if let Ok(window) = opened.await {
                let window: WindowHandle<Strip> = window;
                main.update(cx, |this, _| this.strips.push(window));
            }
        })
        .detach();
    }
}

impl Strip {
    #[cfg_attr(not(windows), allow(clippy::unused_self))]
    fn place(&mut self, cx: &mut Context<Self>) {
        #[cfg(windows)]
        {
            let settings = &self.main.read(cx).settings;
            crate::sys::place_strip(
                self.bar,
                settings.strip_left,
                width(&settings.strip),
                height(settings.strip_small),
            );
        }
        #[cfg(not(windows))]
        let _ = cx;
    }
}

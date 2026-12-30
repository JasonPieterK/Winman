//! A small monitor that stays above other windows. Drag it anywhere.

use super::widgets::Mirror as _;
use gpui::{
    App, AppContext, Bounds, Context, Div, Entity, IntoElement, ParentElement, Pixels, Render,
    Size, Styled, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowHandle,
    WindowKind, WindowOptions, div, prelude::*, px, size,
};

use super::theme::Theme;
use super::widgets::{Look, Press as _, area, button, icon, net_rate, rate, strong, text};
use super::{Conn, Metric, font_of};
use conn_core::saved::Settings;

/// How much larger the large monitor is.
const ZOOM: f32 = 1.35;

/// The sizes of the quick panel, which also has two buttons and a line on the
/// busiest programs.
const PANEL: (f32, f32) = (300.0, 280.0);

fn wanted(settings: &Settings) -> Size<Pixels> {
    let grow = if settings.monitor_big { ZOOM } else { 1.0 };
    let shown = shown(settings).len() as f32;
    let each = match settings.monitor_width {
        1 => 92.,
        2 => 140.,
        _ => 112.,
    };
    if settings.monitor_strip {
        size(px((96. + each * shown) * grow), px(34. * grow))
    } else {
        let wide = match settings.monitor_width {
            1 => 220.,
            2 => 340.,
            _ => 270.,
        };
        size(px(wide * grow), px((36. + 28. * shown) * grow))
    }
}

/// The readings the monitor can show.
pub(super) const LINES: [(&str, Metric); 5] = [
    ("CPU", Metric::Cpu),
    ("GPU", Metric::Gpu),
    ("RAM", Metric::Ram),
    ("Disk", Metric::Disk),
    ("Network", Metric::Net),
];

/// Every reading's name, in the user's order.
pub(super) fn ordered(order: &str) -> Vec<(&'static str, Metric)> {
    let mut all = LINES.to_vec();
    all.sort_by_key(|(name, _)| {
        order
            .split(',')
            .position(|n| n == *name)
            .unwrap_or(LINES.len())
    });
    all
}

fn shown(settings: &Settings) -> Vec<Metric> {
    ordered(&settings.monitor_order)
        .iter()
        .filter(|(name, _)| !settings.monitor_off.split(',').any(|n| n == *name))
        .map(|(_, m)| *m)
        .collect()
}

fn value(main: &Conn, metric: Metric) -> String {
    let r = &main.reading;
    let speed = |(value, unit): (String, &str)| format!("{value} {unit}");
    match metric {
        Metric::Cpu => format!("{:.0}%", r.cpu),
        Metric::Gpu => r.gpu.map_or_else(|| "n/a".into(), |g| format!("{g:.0}%")),
        Metric::Ram => format!("{:.0}%", r.ram as f64 / r.ram_total.max(1) as f64 * 100.0),
        Metric::Disk => speed(rate(r.disk)),
        _ => speed(net_rate(r.net)),
    }
}

/// One reading with its last minute.
pub(super) fn line(main: &Conn, metric: Metric, grow: f32) -> Div {
    let t = main.theme;
    div()
        .flex_rtl()
        .items_center()
        .gap(px(8.))
        .h(px(28. * grow))
        .child(icon(metric.icon(), 14. * grow, t.acct))
        .when(!main.settings.monitor_bare, |el| {
            el.child(text(metric.name(), 12. * grow, t.t3).w(px(52. * grow)))
        })
        .child(div().flex_1().h(px(20. * grow)).child(area(
            main.trace(metric),
            30.0,
            Theme::alpha(t.acc, 0.18),
            t.acc,
        )))
        .child(
            div()
                .flex_rtl()
                .justify_end()
                .w(px(74. * grow))
                .child(strong(value(main, metric), 12.5 * grow, t.t1)),
        )
}

pub struct Mini {
    main: Entity<Conn>,
    /// The quick panel by the clock, not the monitor.
    panel: bool,
    /// The opacity, click and order setting the window was last given.
    dressed: Option<(u32, bool, bool)>,
    /// The size it was last given.
    sized: Option<Size<Pixels>>,
}

impl Render for Mini {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.panel {
            return self.quick(cx).into_any_element();
        }
        let main = self.main.read(cx);
        let look = (
            match main.settings.monitor_opacity {
                0 => 100,
                percent => percent,
            },
            main.settings.monitor_through,
            !main.settings.monitor_below,
        );
        let row = main.settings.monitor_strip;
        let metrics = shown(&main.settings);
        let fit = wanted(&main.settings);
        if self.sized != Some(fit) {
            window.resize(fit);
            self.sized = Some(fit);
        }
        if self.dressed != Some(look) {
            #[cfg(windows)]
            crate::sys::dress_window("Conn monitor", look.0, look.1, look.2);
            self.dressed = Some(look);
        }
        let t = main.theme;
        let big = main.settings.monitor_big;
        let locked = main.settings.monitor_locked;
        let grow = if big { ZOOM } else { 1.0 };
        let button = |id: &'static str, glyph: &'static str, lit: bool| {
            div()
                .id(id)
                .p(px(3.))
                .cursor_pointer()
                .occlude()
                .child(icon(glyph, 13., if lit { t.acct } else { t.t3 }))
        };
        let zoom = button("mini-zoom", if big { "down" } else { "upload" }, false).on_press(
            cx.listener(move |mini, _, _, cx| {
                mini.main.update(cx, |main, cx| {
                    main.settings.monitor_big = !big;
                    main.store_settings();
                    cx.notify();
                });
            }),
        );
        let lock =
            button("mini-lock", "lock", locked).on_press(cx.listener(move |mini, _, _, cx| {
                mini.main.update(cx, |main, cx| {
                    main.settings.monitor_locked = !locked;
                    main.store_settings();
                    cx.notify();
                });
            }));
        let close =
            button("mini-close", "x", false).on_press(|_, window, _| window.remove_window());
        let frame = div()
            .id("mini")
            .flex_rtl()
            .size_full()
            .px(px(12.))
            .bg(t.solid)
            .font_family(font_of(&main.settings))
            .text_color(t.t1)
            .when(!locked, |el| {
                el.window_control_area(WindowControlArea::Drag)
            });
        if row {
            let items = metrics.into_iter().map(|m| {
                div()
                    .flex_rtl()
                    .flex_1()
                    .items_center()
                    .gap(px(4.))
                    .child(icon(m.icon(), 13. * grow, t.acct))
                    .child(strong(value(main, m), 12. * grow, t.t1))
            });
            return frame
                .items_center()
                .gap(px(6.))
                .children(items)
                .child(lock)
                .child(close)
                .into_any_element();
        }
        frame
            .flex_col()
            .py(px(8.))
            .child(
                div()
                    .flex_rtl()
                    .items_center()
                    .child(strong("Conn", 12., t.t2).flex_1())
                    .child(zoom)
                    .child(lock)
                    .child(close),
            )
            .children(metrics.into_iter().map(|m| line(main, m, grow)))
            .into_any_element()
    }
}

impl Mini {
    /// The detail card: every reading, the busiest programs and two buttons.
    fn quick(&mut self, cx: &mut Context<Self>) -> Div {
        let main = self.main.read(cx);
        let t = main.theme;
        let busiest =
            |name: &str, apps: Option<(&String, String)>| {
                apps.map(|(app, amount)| {
                    div()
                        .flex_rtl()
                        .gap(px(6.))
                        .child(text(name.to_owned(), 12., t.t3))
                        .child(div().flex_1().min_w_0().truncate().child(text(
                            app.clone(),
                            12.,
                            t.t1,
                        )))
                        .child(strong(amount, 12., t.t1))
                })
            };
        let cpu = main
            .apps
            .iter()
            .max_by(|a, b| a.cpu.total_cmp(&b.cpu))
            .map(|a| (&a.name, format!("{:.0}%", a.cpu)));
        let ram = main.apps.iter().max_by_key(|a| a.ram).map(|a| {
            (
                &a.name,
                super::widgets::regional(format!("{:.1} GB", a.ram as f64 / f64::from(1 << 30))),
            )
        });
        let owner = self.main.clone();
        let press = |id: &'static str, glyph: &str, words: &'static str, look: Look| {
            button(&t, id, glyph, words, look).h(px(34.)).flex_1()
        };
        div()
            .flex_rtl()
            .flex_col()
            .size_full()
            .p(px(14.))
            .gap(px(4.))
            .bg(t.solid)
            .font_family(font_of(&main.settings))
            .text_color(t.t1)
            .children(
                ordered(&main.settings.monitor_order)
                    .into_iter()
                    .map(|(_, m)| line(main, m, 1.0)),
            )
            .children(busiest("Most CPU", cpu))
            .children(busiest("Most memory", ram))
            .child(div().flex_1())
            .child(
                div()
                    .flex_rtl()
                    .gap(px(8.))
                    .child(
                        press("panel-open", "window", "Open Conn", Look::Quiet).on_press(
                            |_, window, _| {
                                window.remove_window();
                                #[cfg(windows)]
                                crate::sys::show_window();
                            },
                        ),
                    )
                    .child(
                        press("panel-off", "power", "ALL OFF", Look::Danger).on_press(
                            move |_, window, cx| {
                                owner.update(cx, |this, cx| {
                                    this.all_off();
                                    cx.notify();
                                });
                                window.remove_window();
                            },
                        ),
                    ),
            )
    }
}

/// Open the quick panel at the bottom right. It closes when something else is
/// clicked.
pub fn open_panel(main: Entity<Conn>, cx: &mut App) {
    let wanted = size(px(PANEL.0), px(PANEL.1));
    let bounds = cx.primary_display().map_or_else(
        || Bounds::centered(None, wanted, cx),
        |d| {
            let screen = d.bounds();
            Bounds {
                origin: screen.origin
                    + gpui::point(
                        screen.size.width - wanted.width - px(12.),
                        screen.size.height - wanted.height - px(56.),
                    ),
                size: wanted,
            }
        },
    );
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Conn panel".into()),
                appears_transparent: true,
                ..TitlebarOptions::default()
            }),
            kind: WindowKind::PopUp,
            is_resizable: false,
            ..WindowOptions::default()
        },
        move |window, cx| {
            cx.new(|cx: &mut Context<Mini>| {
                cx.observe(&main, |_, _, cx| cx.notify()).detach();
                cx.observe_window_activation(window, |_, window, _| {
                    if !window.is_window_active() {
                        window.remove_window();
                    }
                })
                .detach();
                Mini {
                    main,
                    panel: true,
                    dressed: None,
                    sized: None,
                }
            })
        },
    )
    .detach();
}

/// Open the monitor, or bring up the one already open.
pub fn open(main: Entity<Conn>, cx: &mut App) {
    if let Some(window) = main.read(cx).mini
        && window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let settings = &main.read(cx).settings;
    let wanted = wanted(settings);
    // The top right corner of the main screen.
    let bounds = cx.primary_display().map_or_else(
        || Bounds::centered(None, wanted, cx),
        |d| {
            let screen = d.bounds();
            Bounds {
                origin: screen.origin
                    + gpui::point(screen.size.width - wanted.width - px(16.), px(16.)),
                size: wanted,
            }
        },
    );
    let owner = main.clone();
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Conn monitor".into()),
                appears_transparent: true,
                ..TitlebarOptions::default()
            }),
            kind: WindowKind::PopUp,
            is_resizable: false,
            ..WindowOptions::default()
        },
        move |_, cx| {
            cx.new(|cx| {
                cx.observe(&owner, |_, _, cx| cx.notify()).detach();
                Mini {
                    main: owner,
                    panel: false,
                    dressed: None,
                    sized: None,
                }
            })
        },
    );
    cx.spawn(async move |cx| {
        if let Ok(window) = opened.await {
            let window: WindowHandle<Mini> = window;
            main.update(cx, |this, _| this.mini = Some(window));
        }
    })
    .detach();
}

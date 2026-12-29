//! A small monitor that stays above other windows. Drag it anywhere.

use super::widgets::Mirror as _;
use gpui::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Pixels, Render, Size,
    Styled, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowHandle, WindowKind,
    WindowOptions, div, prelude::*, px, size,
};

use super::theme::Theme;
use super::widgets::{area, icon, net_rate, rate, strong, text};
use super::{Conn, Metric, font_of};

/// How much larger the large monitor is.
const ZOOM: f32 = 1.35;

fn wanted(big: bool, row: bool, shown: usize) -> Size<Pixels> {
    let grow = if big { ZOOM } else { 1.0 };
    let shown = shown as f32;
    if row {
        size(px((96. + 112. * shown) * grow), px(34. * grow))
    } else {
        size(px(270. * grow), px((36. + 28. * shown) * grow))
    }
}

/// The readings the monitor can show.
const LINES: [(&str, Metric); 5] = [
    ("CPU", Metric::Cpu),
    ("GPU", Metric::Gpu),
    ("RAM", Metric::Ram),
    ("Disk", Metric::Disk),
    ("Network", Metric::Net),
];

fn shown(off: &str) -> Vec<Metric> {
    LINES
        .iter()
        .filter(|(name, _)| !off.split(',').any(|n| n == *name))
        .map(|(_, m)| *m)
        .collect()
}

pub struct Mini {
    main: Entity<Conn>,
    /// The opacity and click setting the window was last given.
    dressed: Option<(u32, bool)>,
    /// The size it was last given.
    sized: Option<Size<Pixels>>,
}

impl Render for Mini {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = self.main.read(cx);
        let look = (
            match main.settings.monitor_opacity {
                0 => 100,
                percent => percent,
            },
            main.settings.monitor_through,
        );
        let row = main.settings.monitor_strip;
        let metrics = shown(&main.settings.monitor_off);
        let fit = wanted(main.settings.monitor_big, row, metrics.len());
        if self.sized != Some(fit) {
            window.resize(fit);
            self.sized = Some(fit);
        }
        if self.dressed != Some(look) {
            #[cfg(windows)]
            crate::sys::dress_window("Conn monitor", look.0, look.1);
            self.dressed = Some(look);
        }
        let t = main.theme;
        let r = &main.reading;
        let big = main.settings.monitor_big;
        let locked = main.settings.monitor_locked;
        let grow = if big { ZOOM } else { 1.0 };
        let line = |metric: Metric, value: String| {
            let past = main.trace(metric);
            div()
                .flex_rtl()
                .items_center()
                .gap(px(8.))
                .h(px(28. * grow))
                .child(icon(metric.icon(), 14. * grow, t.acct))
                .child(text(metric.name(), 12. * grow, t.t3).w(px(52. * grow)))
                .child(div().flex_1().h(px(20. * grow)).child(area(
                    past,
                    30.0,
                    Theme::alpha(t.acc, 0.18),
                    t.acc,
                )))
                .child(
                    div()
                        .flex_rtl()
                        .justify_end()
                        .w(px(74. * grow))
                        .child(strong(value, 12.5 * grow, t.t1)),
                )
        };
        let speed = |(value, unit): (String, &str)| format!("{value} {unit}");
        let value = |metric: Metric| match metric {
            Metric::Cpu => format!("{:.0}%", r.cpu),
            Metric::Gpu => r.gpu.map_or_else(|| "n/a".into(), |g| format!("{g:.0}%")),
            Metric::Ram => format!("{:.0}%", r.ram as f64 / r.ram_total.max(1) as f64 * 100.0),
            Metric::Disk => speed(rate(r.disk)),
            _ => speed(net_rate(r.net)),
        };
        let button = |id: &'static str, glyph: &'static str, lit: bool| {
            div()
                .id(id)
                .p(px(3.))
                .cursor_pointer()
                .occlude()
                .child(icon(glyph, 13., if lit { t.acct } else { t.t3 }))
        };
        let zoom = button("mini-zoom", if big { "down" } else { "upload" }, false).on_click(
            cx.listener(move |mini, _, _, cx| {
                mini.main.update(cx, |main, cx| {
                    main.settings.monitor_big = !big;
                    main.store_settings();
                    cx.notify();
                });
            }),
        );
        let lock =
            button("mini-lock", "lock", locked).on_click(cx.listener(move |mini, _, _, cx| {
                mini.main.update(cx, |main, cx| {
                    main.settings.monitor_locked = !locked;
                    main.store_settings();
                    cx.notify();
                });
            }));
        let close =
            button("mini-close", "x", false).on_click(|_, window, _| window.remove_window());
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
                    .child(strong(value(m), 12. * grow, t.t1))
            });
            return frame
                .items_center()
                .gap(px(6.))
                .children(items)
                .child(lock)
                .child(close);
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
            .children(metrics.into_iter().map(|m| line(m, value(m))))
    }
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
    let wanted = wanted(
        settings.monitor_big,
        settings.monitor_strip,
        shown(&settings.monitor_off).len(),
    );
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

//! A small monitor that stays above other windows. Drag it anywhere.

use super::widgets::Mirror as _;
use gpui::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Pixels, Render, Size,
    Styled, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowHandle, WindowKind,
    WindowOptions, div, prelude::*, px, size,
};

use super::theme::Theme;
use super::widgets::{area, icon, net_rate, rate, strong, text};
use super::{Conn, Metric};

/// How much larger the large monitor is.
const ZOOM: f32 = 1.35;

fn wanted(big: bool) -> Size<Pixels> {
    let grow = if big { ZOOM } else { 1.0 };
    size(px(270. * grow), px(176. * grow))
}

pub struct Mini {
    main: Entity<Conn>,
}

impl Render for Mini {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = self.main.read(cx);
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
        div()
            .id("mini")
            .flex_rtl()
            .flex_col()
            .size_full()
            .px(px(12.))
            .py(px(8.))
            .bg(t.solid)
            .font_family("Figtree")
            .text_color(t.t1)
            .when(!locked, |el| {
                el.window_control_area(WindowControlArea::Drag)
            })
            .child(
                div()
                    .flex_rtl()
                    .items_center()
                    .child(strong("Conn", 12., t.t2).flex_1())
                    .child(
                        div()
                            .id("mini-zoom")
                            .p(px(3.))
                            .cursor_pointer()
                            .occlude()
                            .child(icon(if big { "down" } else { "upload" }, 13., t.t3))
                            .on_click(cx.listener(move |mini, _, window, cx| {
                                window.resize(wanted(!big));
                                mini.main.update(cx, |main, cx| {
                                    main.settings.monitor_big = !big;
                                    main.store_settings();
                                    cx.notify();
                                });
                            })),
                    )
                    .child(
                        div()
                            .id("mini-lock")
                            .p(px(3.))
                            .cursor_pointer()
                            .occlude()
                            .child(icon("lock", 13., if locked { t.acct } else { t.t3 }))
                            .on_click(cx.listener(move |mini, _, _, cx| {
                                mini.main.update(cx, |main, cx| {
                                    main.settings.monitor_locked = !locked;
                                    main.store_settings();
                                    cx.notify();
                                });
                            })),
                    )
                    .child(
                        div()
                            .id("mini-close")
                            .p(px(3.))
                            .cursor_pointer()
                            .occlude()
                            .child(icon("x", 13., t.t3))
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(line(Metric::Cpu, format!("{:.0}%", r.cpu)))
            .child(line(
                Metric::Gpu,
                r.gpu.map_or_else(|| "n/a".into(), |g| format!("{g:.0}%")),
            ))
            .child(line(
                Metric::Ram,
                format!("{:.0}%", r.ram as f64 / r.ram_total.max(1) as f64 * 100.0),
            ))
            .child(line(Metric::Disk, speed(rate(r.disk))))
            .child(line(Metric::Net, speed(net_rate(r.net))))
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
    let wanted = wanted(main.read(cx).settings.monitor_big);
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
                Mini { main: owner }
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

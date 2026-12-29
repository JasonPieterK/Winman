//! A small monitor that stays above other windows. Drag it anywhere.

use gpui::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Render, Styled,
    TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowHandle, WindowKind,
    WindowOptions, div, prelude::*, px, size,
};

use super::widgets::{icon, net_rate, rate, spark, strong, text};
use super::{Conn, Metric};

pub struct Mini {
    main: Entity<Conn>,
}

impl Render for Mini {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = self.main.read(cx);
        let t = main.theme;
        let r = &main.reading;
        let line = |metric: Metric, value: String| {
            let top = match metric {
                Metric::Cpu | Metric::Gpu => 100.0,
                Metric::Ram => r.ram_total as f64,
                _ => main
                    .history
                    .iter()
                    .map(|p| p.total[metric as usize])
                    .fold(1_000_000.0, f64::max),
            };
            let past: Vec<f32> = main
                .history
                .iter()
                .skip(main.history.len().saturating_sub(30))
                .map(|p| (p.total[metric as usize] / top.max(1.0)) as f32)
                .collect();
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(28.))
                .child(icon(metric.icon(), 14., t.acct))
                .child(text(metric.name(), 12., t.t3).w(px(52.)))
                .child(div().flex_1().h(px(20.)).child(spark(past, t.c3, t.acc, 2)))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .w(px(74.))
                        .child(strong(value, 12.5, t.t1)),
                )
        };
        let speed = |(value, unit): (String, &str)| format!("{value} {unit}");
        div()
            .id("mini")
            .flex()
            .flex_col()
            .size_full()
            .px(px(12.))
            .py(px(8.))
            .bg(t.solid)
            .font_family("Figtree")
            .text_color(t.t1)
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(strong("Conn", 12., t.t2).flex_1())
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
    let wanted = size(px(270.), px(176.));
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

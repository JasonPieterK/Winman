//! What starts with Windows, with a switch on each.

use conn_core::startup::Item;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Styled, div, prelude::*, px, uniform_list,
};

use super::Conn;
use super::table::{Column, cell, empty, frame, row};
use super::widgets::{icon, strong, text};

const COLUMNS: [Column; 4] = [
    ("Name", 250.),
    ("Command", 0.),
    ("Where", 230.),
    ("At start", 110.),
];

impl Conn {
    fn startup_row(&self, i: usize, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let on = item.enabled;
        let (place, name) = (item.place, item.name.clone());
        let switch = div()
            .id(("startup", i))
            .flex()
            .items_center()
            .w(px(52.))
            .h(px(28.))
            .p(px(3.))
            .rounded(px(14.))
            .bg(if on {
                gpui::Hsla::from(t.acc)
            } else {
                gpui::Hsla::from(t.well)
            })
            .border_1()
            .border_color(t.line)
            .cursor_pointer()
            .when(on, |el| el.justify_end())
            .child(div().size(px(20.)).rounded(px(10.)).bg(t.pill))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.do_startup(place, &name, !on);
                cx.notify();
            }));
        row(&t)
            .child(
                cell(COLUMNS[0])
                    .child(icon("startup", 14., t.t3))
                    .child(strong(item.name.clone(), 13.5, t.t1).truncate()),
            )
            .child(cell(COLUMNS[1]).child(text(item.command.clone(), 12.5, t.t3).truncate()))
            .child(cell(COLUMNS[2]).child(text(item.place.name(), 12.5, t.t2).truncate()))
            .child(cell(COLUMNS[3]).child(switch).child(text(
                if on { "On" } else { "Off" },
                12.5,
                t.t2,
            )))
            .into_any_element()
    }

    pub(super) fn startup_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let needle = self.filter.to_lowercase();
        let rows: Vec<Item> = self
            .startup
            .iter()
            .filter(|i| {
                needle.is_empty()
                    || i.name.to_lowercase().contains(&needle)
                    || i.command.to_lowercase().contains(&needle)
            })
            .cloned()
            .collect();
        let list = if rows.is_empty() {
            empty(&t, "Nothing to show yet.".to_owned())
        } else {
            uniform_list(
                "startup-list",
                rows.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|i| rows.get(i).map(|x| this.startup_row(i, x, cx)))
                        .collect::<Vec<_>>()
                }),
            )
            .size_full()
            .into_any_element()
        };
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
                    .child(self.search_box("Type to search"))
                    .child(text(
                        "Off keeps the entry and writes the same note Task Manager writes. Scheduled tasks and Store apps are not listed.",
                        12.5,
                        t.t3,
                    ).flex_1().min_w_0()),
            )
            .child(frame(&t, &COLUMNS, list))
            .into_any_element()
    }
}

//! What starts with Windows, with a switch on each.

use super::widgets::Mirror as _;
use conn_core::startup::Item;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Styled, div, prelude::*, px, uniform_list,
};

use super::processes::csv;
use super::table::{Column, cell, empty, frame, row};
use super::theme::Theme;
use super::widgets::{Look, Press as _, button, icon, strong, text};
use super::{Conn, Dialog};

const COLUMNS: [Column; 5] = [
    ("Name", 250.),
    ("Command", 0.),
    ("Where", 200.),
    ("At start", 110.),
    ("", 40.),
];

impl Conn {
    fn startup_row(&self, i: usize, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let on = item.enabled;
        let locked = item.locked;
        let (place, name) = (item.place, item.name.clone());
        let (gone, title) = (item.name.clone(), item.title.clone());
        let switch = div()
            .id(("startup", i))
            .flex_rtl()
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
            .when(on, |el| el.justify_end())
            .child(div().size(px(20.)).rounded(px(10.)).bg(t.pill))
            .when(locked, |el| el.opacity(0.4))
            .when(!locked, |el| {
                el.cursor_pointer()
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.do_startup(place, &name, !on);
                        cx.notify();
                    }))
            });
        let delete = item.deletable().then(|| {
            div()
                .id(("startup-delete", i))
                .flex_rtl()
                .items_center()
                .justify_center()
                .size(px(30.))
                .rounded(px(15.))
                .cursor_pointer()
                .hover(|s| s.bg(Theme::alpha(t.bad, 0.25)))
                .child(icon("trash", 15., t.t3))
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.dialog = Some(Dialog::DeleteStartup {
                        place,
                        name: gone.clone(),
                        title: title.clone(),
                    });
                    cx.notify();
                }))
        });
        let command = if item.broken {
            text(format!("Missing file: {}", item.command), 12.5, t.bad)
        } else {
            text(item.command.clone(), 12.5, t.t3)
        };
        let key = format!("start~{}", item.name);
        let note = self.note_of(&key).to_owned();
        let switches = self.pin_and_note(i, key, cx);
        row(&t)
            .child(
                cell(COLUMNS[0])
                    .child(icon(
                        match (locked, item.broken) {
                            (true, _) => "lock",
                            (_, true) => "alert",
                            _ => "startup",
                        },
                        14.,
                        if item.broken { t.bad } else { t.t3 },
                    ))
                    .child(strong(item.title.clone(), 13.5, t.t1).truncate())
                    .child(text(note, 12., t.acct).truncate().flex_1().min_w_0())
                    .children(switches),
            )
            .child(cell(COLUMNS[1]).child(command.truncate()))
            .child(cell(COLUMNS[2]).child(text(item.place.name(), 12.5, t.t2).truncate()))
            .child(cell(COLUMNS[3]).child(switch).child(text(
                if on { "On" } else { "Off" },
                12.5,
                t.t2,
            )))
            .child(cell(COLUMNS[4]).children(delete))
            .into_any_element()
    }

    pub(super) fn startup_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let needle = self.filter.to_lowercase();
        let mut rows: Vec<Item> = self
            .startup
            .iter()
            .filter(|i| {
                needle.is_empty()
                    || i.title.to_lowercase().contains(&needle)
                    || i.place.name().to_lowercase().contains(&needle)
                    || i.command.to_lowercase().contains(&needle)
            })
            .cloned()
            .collect();
        rows.sort_by_cached_key(|i| !self.pinned(&format!("start~{}", i.name)));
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
            .flex_rtl()
            .flex_col()
            .size_full()
            .gap(px(12.))
            .child(
                div()
                    .flex_rtl()
                    .flex_none()
                    .items_center()
                    .gap(px(14.))
                    .child(self.search_box("Type to search"))
                    .child(text(
                        "Off keeps the entry. Delete saves a copy in Conn's folder first. Store apps can only be switched off.",
                        12.5,
                        t.t3,
                    ).flex_1().min_w_0())
                    .child(
                        button(&t, "startup-csv", "download", "Export", Look::Quiet)
                            .h(px(36.))
                            .on_press(cx.listener(|this, _, _, cx| {
                                let mut out = String::from("Name,From,On,Command\r\n");
                                for i in &this.startup {
                                    out += &format!(
                                        "{},{},{},{}\r\n",
                                        csv(&i.title),
                                        csv(i.place.name()),
                                        i.enabled,
                                        csv(&i.command)
                                    );
                                }
                                this.save_document("conn-startup.csv", &out);
                                cx.notify();
                            })),
                    ),
            )
            .child(frame(&t, &COLUMNS, list))
            .into_any_element()
    }
}

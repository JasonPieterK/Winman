//! Who is talking to whom.

use conn_core::Connection;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Styled, div, prelude::*, px, uniform_list,
};

use super::table::{Column, cell, empty, frame, row};
use super::widgets::{icon, strong, text};
use super::{Conn, Dialog};

const COLUMNS: [Column; 6] = [
    ("App", 0.),
    ("Protocol", 80.),
    ("Local", 250.),
    ("Remote", 250.),
    ("State", 110.),
    ("", 40.),
];

impl Conn {
    /// The app key and name that own a process id.
    fn owner(&self, pid: u32) -> (String, String) {
        self.apps
            .iter()
            .find(|a| a.procs.iter().any(|p| p.pid == pid))
            .map_or_else(
                || (String::new(), format!("PID {pid}")),
                |a| (a.key.clone(), a.name.clone()),
            )
    }

    fn connection_row(&self, i: usize, c: Connection, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (key, name) = self.owner(c.pid);
        let close = c.can_close();
        row(&t)
            .child(
                cell(COLUMNS[0])
                    .child(self.app_tile(&key, 28.))
                    .child(strong(name, 13.5, t.t1).truncate()),
            )
            .child(cell(COLUMNS[1]).child(text(c.protocol(), 12.5, t.t2)))
            .child(cell(COLUMNS[2]).child(text(c.local.to_string(), 12.5, t.t2).truncate()))
            .child(
                cell(COLUMNS[3]).child(
                    text(
                        c.remote.map_or_else(String::new, |r| r.to_string()),
                        12.5,
                        t.t2,
                    )
                    .truncate(),
                ),
            )
            .child(cell(COLUMNS[4]).child(text(c.state.name(), 12.5, t.t3)))
            .child(cell(COLUMNS[5]).when(close, |el| {
                el.child(
                    div()
                        .id(("cut", i))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(28.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .hover(|s| s.bg(t.badbg))
                        .child(icon("x", 14., t.t3))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dialog = Some(Dialog::Cut(c));
                            cx.notify();
                        })),
                )
            }))
            .into_any_element()
    }

    pub(super) fn network_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let needle = self.filter.to_lowercase();
        let mut rows: Vec<(String, Connection)> = self
            .connections
            .iter()
            .map(|c| (self.owner(c.pid).1, *c))
            .filter(|(name, c)| {
                needle.is_empty()
                    || name.to_lowercase().contains(&needle)
                    || c.local.to_string().contains(&needle)
                    || c.remote.is_some_and(|r| r.to_string().contains(&needle))
                    || c.protocol().to_lowercase() == needle
            })
            .collect();
        // Grouped by app, live connections first.
        rows.sort_by_key(|(name, c)| {
            (
                c.remote.is_none(),
                name.to_lowercase(),
                c.local.port(),
                !c.tcp,
            )
        });
        let shown = rows.len();
        let list = if rows.is_empty() {
            empty(&t, "No connections match.".to_owned())
        } else {
            uniform_list(
                "connection-list",
                shown,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|i| rows.get(i).map(|x| this.connection_row(i, x.1, cx)))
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
                    .child(self.search_box("Type an app, address or port"))
                    .child(div().flex_1())
                    .child(text(format!("{shown} shown"), 13., t.t3)),
            )
            .child(frame(&t, &COLUMNS, list))
            .into_any_element()
    }
}

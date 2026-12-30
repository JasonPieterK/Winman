//! Who is talking to whom.

use super::widgets::Mirror as _;
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use conn_core::Connection;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Styled, div, prelude::*, px, uniform_list,
};

use super::processes::csv;
use super::table::{Column, cell, empty, frame, row};
use super::widgets::{Look, Press as _, button, icon, net_rate, strong, text};
use super::{Conn, Dialog};

const BY_APP: [Column; 6] = [
    ("App", 0.),
    ("Receiving", 130.),
    ("Sending", 130.),
    ("Connections", 120.),
    ("Waiting", 90.),
    ("Other computers", 140.),
];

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
                        .flex_rtl()
                        .items_center()
                        .justify_center()
                        .size(px(28.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .hover(|s| s.bg(t.badbg))
                        .child(icon("x", 14., t.t3))
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.dialog = Some(Dialog::Cut(c));
                            cx.notify();
                        })),
                )
            }))
            .into_any_element()
    }

    /// One row for each app: how many connections it has and to how many
    /// other computers.
    fn by_app(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let mut apps: BTreeMap<(String, String), (usize, usize, BTreeSet<IpAddr>)> =
            BTreeMap::new();
        for c in &self.connections {
            let (key, name) = self.owner(c.pid);
            let found = apps.entry((name, key)).or_default();
            match c.remote {
                Some(remote) => {
                    found.0 += 1;
                    found.2.insert(remote.ip());
                }
                None => found.1 += 1,
            }
        }
        let needle = self.filter.to_lowercase();
        let mut apps: Vec<_> = apps
            .into_iter()
            .filter(|((name, _), _)| name.to_lowercase().contains(&needle))
            .collect();
        apps.sort_by_cached_key(|((_, key), (live, waiting, _))| {
            let moved = self.net_use.get(key).map_or(0, |t| t.received + t.sent);
            (
                !self.pinned(&format!("net~{key}")),
                std::cmp::Reverse((moved, *live, *waiting)),
            )
        });
        let rows = apps
            .into_iter()
            .enumerate()
            .map(|(i, ((name, key), found))| {
                let wanted = name.clone();
                let used = self.net_use.get(&key).copied().unwrap_or_default();
                let speed = |bytes: u64| {
                    if self.net_note.is_some() {
                        "n/a".to_owned()
                    } else {
                        let (value, unit) = net_rate(bytes);
                        format!("{value} {unit}")
                    }
                };
                let (down, up) = (speed(used.received), speed(used.sent));
                let note_key = format!("net~{key}");
                let note = self.note_of(&note_key).to_owned();
                let switches = self.pin_and_note(i, note_key, cx);
                row(&t)
                    .id(("by-app", i))
                    .flex_none()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.well))
                    .child(
                        cell(BY_APP[0])
                            .child(self.app_tile(&key, 28.))
                            .child(strong(name, 13.5, t.t1).truncate())
                            .child(text(note, 12., t.acct).truncate().flex_1().min_w_0())
                            .children(switches),
                    )
                    .child(cell(BY_APP[1]).child(text(down, 13., t.t1)))
                    .child(cell(BY_APP[2]).child(text(up, 13., t.t1)))
                    .child(cell(BY_APP[3]).child(text(found.0.to_string(), 13., t.t2)))
                    .child(cell(BY_APP[4]).child(text(found.1.to_string(), 13., t.t2)))
                    .child(cell(BY_APP[5]).child(text(found.2.len().to_string(), 13., t.t2)))
                    // Its own connections.
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.filter.clone_from(&wanted);
                        this.group_network = false;
                        cx.notify();
                    }))
            });
        frame(
            &t,
            &BY_APP,
            div()
                .id("by-app-list")
                .flex_rtl()
                .flex_col()
                .size_full()
                .overflow_y_scroll()
                .children(rows)
                .into_any_element(),
        )
        .into_any_element()
    }

    pub(super) fn network_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let needle = self.filter.to_lowercase();
        let kind = self.connection_filter;
        let mut rows: Vec<(String, Connection)> = self
            .connections
            .iter()
            .filter(|c| match kind {
                1 => c.tcp,
                2 => !c.tcp,
                3 => c.remote.is_none(),
                4 => c.remote.is_some(),
                _ => true,
            })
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
        rows.sort_by_cached_key(|(name, c)| {
            (
                !self.pinned(&format!("net~{}", self.owner(c.pid).0)),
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
                    .child(self.search_box("Type an app, address or port"))
                    .child(div().flex_1())
                    .child(text(format!("{shown} shown"), 13., t.t3))
                    .child(self.segments(
                        "network-kind",
                        &["All", "TCP", "UDP", "Waiting", "Connected"],
                        self.connection_filter,
                        82.,
                        true,
                        |this, i| this.connection_filter = i,
                        cx,
                    ))
                    .child(
                        button(&t, "network-csv", "download", "Export", Look::Quiet)
                            .h(px(36.))
                            .on_press(cx.listener(|this, _, _, cx| {
                                let mut out = String::from("App,Protocol,Local,Remote,State\r\n");
                                for c in &this.connections {
                                    out += &format!(
                                        "{},{},{},{},{}\r\n",
                                        csv(&this.owner(c.pid).1),
                                        c.protocol(),
                                        c.local,
                                        c.remote.map_or_else(String::new, |r| r.to_string()),
                                        c.state.name()
                                    );
                                }
                                this.save_document("conn-connections.csv", &out);
                                cx.notify();
                            })),
                    )
                    .child(self.segments(
                        "network-group",
                        &["Each", "By app"],
                        usize::from(self.group_network),
                        76.,
                        true,
                        |this, i| this.group_network = i == 1,
                        cx,
                    )),
            )
            .when_some(
                self.net_note.clone().filter(|_| self.group_network),
                |el, note| el.child(text(note, 13., t.t3)),
            )
            .child(if self.group_network {
                self.by_app(cx)
            } else {
                frame(&t, &COLUMNS, list).into_any_element()
            })
            .into_any_element()
    }
}

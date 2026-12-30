//! Windows services: what runs, and start, stop and restart.

use super::widgets::Mirror as _;
use conn_core::services::{Action, Service, Start, State, deletable};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Styled, div, prelude::*, px, uniform_list,
};

use super::processes::csv;
use super::table::{Column, cell, empty, frame, row};
use super::theme::Theme;
use super::widgets::{Look, Press as _, button, icon, strong, text};
use super::{Conn, Dialog};

const COLUMNS: [Column; 5] = [
    ("Service", 0.),
    ("Short name", 230.),
    ("Status", 120.),
    ("Starts", 120.),
    ("PID", 80.),
];

impl Conn {
    /// Stopping and disabling wait for a yes. The rest goes at once.
    fn ask_service(&mut self, name: &str, action: Action) {
        let dangerous = matches!(
            action,
            Action::Stop | Action::Restart | Action::Delete | Action::SetStart(Start::Disabled)
        );
        if dangerous {
            self.dialog = Some(Dialog::Service {
                name: name.to_owned(),
                action,
            });
        } else {
            self.do_service(name, action);
        }
    }

    fn service_row(&self, i: usize, s: &Service, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let on = self.service == s.name;
        let name = s.name.clone();
        let (state, ink) = match s.state {
            State::Running => ("Running", t.ok),
            State::Stopped => ("Stopped", t.t3),
            State::Paused => ("Paused", t.acct),
            State::Changing => ("Changing", t.acct),
        };
        let key = format!("svc~{}", s.name);
        let note = self.note_of(&key).to_owned();
        let switches = self.pin_and_note(i, key, cx);
        row(&t)
            .id(("service", i))
            .cursor_pointer()
            .when(on, |el| el.bg(t.well))
            .hover(|x| x.bg(Theme::alpha(t.t1, 0.07)))
            .on_press(cx.listener(move |this, _, _, cx| {
                this.service.clone_from(&name);
                cx.notify();
            }))
            .child(
                cell(COLUMNS[0])
                    .child(icon(if s.locked { "lock" } else { "perf" }, 14., t.t3))
                    .child(strong(s.display.clone(), 13.5, t.t1).truncate())
                    .child(text(note, 12., t.acct).truncate().flex_1().min_w_0())
                    .children(switches),
            )
            .child(cell(COLUMNS[1]).child(text(s.name.clone(), 12.5, t.t2).truncate()))
            .child(cell(COLUMNS[2]).child(text(state, 13., ink)))
            .child(cell(COLUMNS[3]).child(text(s.start.name(), 13., t.t2)))
            .child(cell(COLUMNS[4]).child(text(
                if s.pid == 0 {
                    String::new()
                } else {
                    s.pid.to_string()
                },
                13.,
                t.t2,
            )))
            .into_any_element()
    }

    fn service_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let mut bar = div()
            .flex_rtl()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(42.))
            .child(self.search_box("Search, or Shift+letter").w(px(260.)))
            .child(self.segments(
                "service-filter",
                &["All", "Running", "Stopped", "Not Windows"],
                self.service_filter,
                96.,
                true,
                |this, i| this.service_filter = i,
                cx,
            ))
            .child(
                button(&t, "service-csv", "download", "Export", Look::Quiet)
                    .h(px(36.))
                    .on_press(cx.listener(|this, _, _, cx| {
                        let mut out = String::from("Service,Name,State,Start,Command\r\n");
                        for s in &this.services {
                            out += &format!(
                                "{},{},{:?},{},{}\r\n",
                                csv(&s.display),
                                csv(&s.name),
                                s.state,
                                s.start.name(),
                                csv(&s.path)
                            );
                        }
                        this.save_document("conn-services.csv", &out);
                        cx.notify();
                    })),
            )
            .child(div().flex_1());
        let Some(s) = self.services.iter().find(|s| s.name == self.service) else {
            return bar
                .child(text("Pick a service to start or stop it.", 13., t.t3))
                .into_any_element();
        };
        if s.locked {
            return bar
                .child(icon("lock", 15., t.acct))
                .child(text(
                    "Windows, security or anti-cheat needs this one. Conn never changes it.",
                    13.,
                    t.t2,
                ))
                .into_any_element();
        }
        let act = |id: &'static str, glyph: &str, label: &'static str, action: Action| {
            let name = s.name.clone();
            button(&t, id, glyph, label, Look::Quiet).on_press(cx.listener(
                move |this, _, _, cx| {
                    this.ask_service(&name, action);
                    cx.notify();
                },
            ))
        };
        if s.state == State::Stopped {
            bar = bar.child(act("start", "play", "Start", Action::Start));
        } else {
            bar = bar.child(act("stop", "x", "Stop", Action::Stop)).child(act(
                "restart",
                "undo",
                "Restart",
                Action::Restart,
            ));
        }
        let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
        if deletable(&s.name, &s.path, &windows) {
            bar = bar.child(act("delete", "trash", "Delete", Action::Delete));
        }
        let kinds = [Start::Automatic, Start::Manual, Start::Disabled];
        let current = kinds.iter().position(|k| *k == s.start).unwrap_or(1);
        let name = s.name.clone();
        bar.child(self.segments(
            "start-type",
            &["Automatic", "Manual", "Disabled"],
            current,
            92.,
            true,
            move |this, i| this.ask_service(&name, Action::SetStart(kinds[i])),
            cx,
        ))
        .into_any_element()
    }

    /// The services shown, with the pinned ones first.
    pub(super) fn service_rows(&self) -> Vec<Service> {
        let needle = self.filter.to_lowercase();
        let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
        let mut rows: Vec<Service> = self
            .services
            .iter()
            .filter(|s| match self.service_filter {
                1 => s.state == State::Running,
                2 => s.state == State::Stopped,
                3 => deletable(&s.name, &s.path, &windows),
                _ => true,
            })
            .filter(|s| {
                needle.is_empty()
                    || s.display.to_lowercase().contains(&needle)
                    || s.name.to_lowercase().contains(&needle)
            })
            .cloned()
            .collect();
        rows.sort_by_cached_key(|s| !self.pinned(&format!("svc~{}", s.name)));
        rows
    }

    pub(super) fn services_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let rows = self.service_rows();
        let list = if rows.is_empty() {
            let words = self
                .services_error
                .clone()
                .unwrap_or_else(|| "Nothing to show yet.".to_owned());
            empty(&t, words)
        } else {
            uniform_list(
                "service-list",
                rows.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|i| rows.get(i).map(|s| this.service_row(i, s, cx)))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.service_scroll)
            .size_full()
            .into_any_element()
        };
        div()
            .flex_rtl()
            .flex_col()
            .size_full()
            .gap(px(12.))
            .child(self.service_bar(cx))
            .child(frame(&t, &COLUMNS, list))
            .into_any_element()
    }
}

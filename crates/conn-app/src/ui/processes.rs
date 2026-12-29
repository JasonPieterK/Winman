//! Every running app, with its processes one click away.

use conn_core::{App as PcApp, Kind};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Styled, div, prelude::*, px, uniform_list,
};

use super::theme::Theme;
use super::widgets::{Look, button, card, gigabytes, icon, rate, strong, text};
use super::{Conn, Page, Sort};

#[derive(Clone)]
struct Row {
    key: String,
    name: String,
    /// `None` for an app row, the process id for a row under it.
    pid: Option<u32>,
    count: usize,
    kind: Kind,
    cpu: f32,
    gpu: Option<f32>,
    ram: u64,
    disk: u64,
}

const COLUMN: f32 = 96.0;

impl Conn {
    fn rows(&self) -> Vec<Row> {
        let needle = self.filter.to_lowercase();
        let mut apps: Vec<&PcApp> = self
            .apps
            .iter()
            .filter(|a| {
                needle.is_empty()
                    || a.name.to_lowercase().contains(&needle)
                    || a.key.contains(&needle)
                    || a.procs.iter().any(|p| p.pid.to_string() == needle)
                    || a.exe
                        .as_ref()
                        .is_some_and(|e| e.to_string_lossy().to_lowercase().contains(&needle))
            })
            .collect();
        apps.sort_by(|a, b| {
            match self.sort {
                Sort::Cpu => b.cpu.total_cmp(&a.cpu),
                Sort::Memory => b.ram.cmp(&a.ram),
                Sort::Disk => b.disk.cmp(&a.disk),
                Sort::Gpu => b.gpu.unwrap_or(0.0).total_cmp(&a.gpu.unwrap_or(0.0)),
                Sort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            }
            .then_with(|| a.key.cmp(&b.key))
        });
        let mut rows = Vec::new();
        for app in apps {
            rows.push(Row {
                key: app.key.clone(),
                name: app.name.clone(),
                pid: None,
                count: app.procs.len(),
                kind: app.kind,
                cpu: app.cpu,
                gpu: app.gpu,
                ram: app.ram,
                disk: app.disk,
            });
            if self.expanded.contains(&app.key) {
                let mut procs = app.procs.clone();
                procs.sort_by_key(|p| std::cmp::Reverse(p.ram));
                rows.extend(procs.into_iter().map(|p| Row {
                    key: app.key.clone(),
                    name: app.key.clone(),
                    pid: Some(p.pid),
                    count: 1,
                    kind: app.kind,
                    cpu: p.cpu,
                    gpu: p.gpu,
                    ram: p.ram,
                    disk: p.disk,
                }));
            }
        }
        rows
    }

    fn process_row(&self, i: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let number = |value: String| {
            div()
                .w(px(COLUMN))
                .flex()
                .justify_end()
                .child(text(value, 13.5, t.t2))
        };
        let child = row.pid.is_some();
        let open = self.expanded.contains(&row.key);
        let toggle = row.key.clone();
        let pick = row.key.clone();
        let close = row.key.clone();
        let summary = self.limits(&row.key).summary();
        let status = if row.kind.locked() {
            (
                "lock",
                t.t3,
                match row.kind {
                    Kind::Windows => "Windows".to_owned(),
                    Kind::Shield => "Security".to_owned(),
                    Kind::Game => "Protected game".to_owned(),
                    _ => "Conn".to_owned(),
                },
            )
        } else if summary.is_empty() {
            ("controls", t.t3, "Neutral".to_owned())
        } else {
            ("controls", t.acct, summary)
        };
        let changeable = row.kind == Kind::App && !child;
        let file = (!child)
            .then(|| self.app(&row.key).and_then(|a| a.exe.clone()))
            .flatten();
        div()
            .id(("process", i))
            .flex()
            .items_center()
            .w_full()
            .h(px(44.))
            .px(px(10.))
            .border_b_1()
            .border_color(t.line)
            .hover(|s| s.bg(Theme::alpha(t.t1, 0.06)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(10.))
                    .when(child, |el| el.pl(px(62.)))
                    .when(!child, |el| {
                        el.child(
                            div()
                                .id(("expand", i))
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(26.))
                                .rounded(px(8.))
                                .cursor_pointer()
                                .hover(|s| s.bg(Theme::alpha(t.t1, 0.1)))
                                .child(icon(if open { "down" } else { "chevron" }, 14., t.t3))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.expanded.remove(&toggle) {
                                        this.expanded.insert(toggle.clone());
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(self.app_tile(&row.key, 28.))
                    })
                    .child(
                        strong(row.name.clone(), 13.5, if child { t.t3 } else { t.t1 }).truncate(),
                    ),
            )
            .child(number(match row.pid {
                Some(pid) => format!("PID {pid}"),
                None => row.count.to_string(),
            }))
            .child(number(format!("{:.1}%", row.cpu)))
            .child(number(
                row.gpu
                    .map_or_else(|| "n/a".to_owned(), |g| format!("{g:.1}%")),
            ))
            .child(number(gigabytes(row.ram)))
            .child(number({
                let (v, u) = rate(row.disk);
                format!("{v} {u}")
            }))
            .child(
                div()
                    .id(("status", i))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .w(px(220.))
                    .pl(px(22.))
                    .when(changeable, |el| {
                        el.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected.clone_from(&pick);
                                this.open(Page::Controls);
                                cx.notify();
                            }))
                    })
                    .when(!child, |el| {
                        el.child(icon(status.0, 14., status.1))
                            .child(text(status.2, 12.5, status.1).min_w_0().truncate())
                    }),
            )
            .child(div().w(px(34.)).when_some(file, |el, file| {
                el.child(
                    div()
                        .id(("open-file", i))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(30.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .hover(|s| s.bg(Theme::alpha(t.t1, 0.12)))
                        .child(icon("folder", 14., t.t3))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_path(&file);
                            cx.notify();
                        })),
                )
            }))
            .child(div().w(px(34.)).when(changeable, |el| {
                el.child(
                    div()
                        .id(("end", i))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(30.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .hover(|s| s.bg(t.badbg))
                        .child(icon("x", 14., t.t3))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ask_close(&close);
                            cx.notify();
                        })),
                )
            }))
            .into_any_element()
    }

    pub(super) fn processes(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let rows = self.rows();
        let search = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .w(px(340.))
            .h(px(40.))
            .px(px(16.))
            .rounded(px(20.))
            .bg(t.well)
            .border_1()
            .border_color(if self.filter.is_empty() {
                t.line
            } else {
                t.acc
            })
            .child(icon("search", 16., t.t3))
            .child(if self.filter.is_empty() {
                text("Type to search by name, PID or path", 13.5, t.t3)
            } else {
                strong(self.filter.clone(), 13.5, t.t1)
            });
        let head = |label: &'static str, sort: Option<Sort>, i: usize, cx: &mut Context<Self>| {
            let on = sort == Some(self.sort);
            div()
                .id(("sort", i))
                .flex()
                .justify_end()
                .items_center()
                .gap(px(4.))
                .w(px(COLUMN))
                .when(on, |el| el.child(icon("down", 12., t.acct)))
                .child(strong(label, 12., if on { t.acct } else { t.t3 }))
                .when_some(sort, |el, sort| {
                    el.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sort = sort;
                            cx.notify();
                        }))
                })
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(34.))
            .px(px(10.))
            .border_b_1()
            .border_color(t.line)
            .child(
                div().flex_1().child(
                    head("Name", Some(Sort::Name), 0, cx)
                        .justify_start()
                        .w_auto(),
                ),
            )
            .child(head("Processes", None, 1, cx))
            .child(head("CPU", Some(Sort::Cpu), 2, cx))
            .child(head("GPU", Some(Sort::Gpu), 3, cx))
            .child(head("Memory", Some(Sort::Memory), 4, cx))
            .child(head("Disk", Some(Sort::Disk), 5, cx))
            .child(
                div()
                    .w(px(220.))
                    .pl(px(22.))
                    .child(strong("Controls", 12., t.t3)),
            )
            .child(div().w(px(68.)));

        let count = rows.len();
        let list = uniform_list(
            "process-list",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| rows.get(i).map(|r| this.process_row(i, r, cx)))
                    .collect::<Vec<_>>()
            }),
        )
        .size_full();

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
                    .child(search)
                    .child(div().flex_1())
                    .child(
                        button(&t, "export", "download", "Export CSV", Look::Quiet)
                            .h(px(40.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.export();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                card(&t)
                    .flex_1()
                    .min_h_0()
                    .px(px(10.))
                    .py(px(6.))
                    .child(header)
                    .child(div().flex_1().min_h_0().child(list)),
            )
            .into_any_element()
    }

    /// Save the list as it stands to the user's Documents folder.
    fn export(&mut self) {
        let mut out = String::from(
            "Name,Process count,CPU %,GPU %,Memory bytes,Disk bytes per second,Path\r\n",
        );
        // A spreadsheet must not read a program's name as a formula.
        let field = |value: &str| {
            let safe = if value.starts_with(['=', '+', '-', '@']) {
                format!("'{value}")
            } else {
                value.to_owned()
            };
            format!("\"{}\"", safe.replace('"', "\"\""))
        };
        for a in &self.apps {
            let path = a
                .exe
                .as_ref()
                .map_or_else(String::new, |e| e.display().to_string());
            out += &format!(
                "{},{},{:.1},{},{},{},{}\r\n",
                field(&a.name),
                a.procs.len(),
                a.cpu,
                a.gpu.map_or_else(String::new, |g| format!("{g:.1}")),
                a.ram,
                a.disk,
                field(&path),
            );
        }
        let base = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        let Some(folder) = base.map(|b| std::path::PathBuf::from(b).join("Documents")) else {
            self.notice = Some("No Documents folder to save to.".to_owned());
            return;
        };
        let file = folder.join("conn-processes.csv");
        if self.demo {
            self.notice = Some(format!("Would save the list to {}", file.display()));
            return;
        }
        let saved = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, out));
        self.notice = Some(match saved {
            Ok(()) => format!("Saved to {}", file.display()),
            Err(e) => format!("The list could not be saved: {e}"),
        });
    }
}

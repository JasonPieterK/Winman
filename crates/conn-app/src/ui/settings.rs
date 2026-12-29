//! The window's own choices, the power plan and putting Conn on the PC.

use conn_core::journal::data_dir;
use conn_core::saved;
use conn_core::update::SOURCE;
use gpui::{AnyElement, Context, Div, IntoElement, ParentElement, Styled, div, prelude::*, px};

use super::widgets::{Look, button, card, icon, strong, text};
use super::{Conn, Dialog, Page};
use crate::updater;
use crate::worker::Command;

/// The pages Conn can open on.
const FIRST: [&str; 4] = ["Overview", "Controls", "Processes", "Performance"];

impl Conn {
    pub(super) fn store_settings(&mut self) {
        if !self.demo && saved::write(&saved::settings_file(), &self.settings.to_text()).is_err() {
            self.notice = Some("The settings could not be written.".to_owned());
        }
    }

    fn setting(
        &self,
        glyph: &str,
        title: &'static str,
        words: &'static str,
        control: AnyElement,
    ) -> Div {
        let t = self.theme;
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(10.))
            .border_b_1()
            .border_color(t.line)
            .child(icon(glyph, 17., t.acct))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(strong(title, 14., t.t1))
                    .child(text(words, 12., t.t3)),
            )
            .child(control)
    }

    fn on_off(
        &self,
        id: &'static str,
        on: bool,
        set: impl Fn(&mut Conn, bool) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.segments(
            id,
            &["Off", "On"],
            usize::from(on),
            64.,
            true,
            move |this, i| set(this, i == 1),
            cx,
        )
    }

    pub(super) fn settings_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let heading = |words: &'static str| strong(words, 16., t.t1).pb(px(4.));

        let theme = self.segments(
            "set-theme",
            &["Dark", "Light"],
            usize::from(t.light),
            76.,
            true,
            |this, i| {
                if this.theme.light != (i == 1) {
                    this.switch_theme();
                }
            },
            cx,
        );
        let tray = self.on_off(
            "set-tray",
            self.settings.close_to_tray,
            |this, on| {
                this.settings.close_to_tray = on;
                this.store_settings();
            },
            cx,
        );
        let top = self.on_off(
            "set-top",
            self.settings.on_top,
            |this, on| {
                this.settings.on_top = on;
                #[cfg(windows)]
                if !this.demo {
                    crate::sys::set_on_top(on);
                }
                this.store_settings();
            },
            cx,
        );
        let sign_in = self.on_off(
            "set-sign-in",
            self.at_sign_in,
            |this, on| {
                this.set_at_sign_in(on);
            },
            cx,
        );
        let first = FIRST
            .iter()
            .position(|n| *n == self.settings.start_page)
            .unwrap_or(0);
        let first = self.segments(
            "set-first",
            &FIRST,
            first,
            96.,
            true,
            |this, i| {
                this.settings.start_page = FIRST[i].to_owned();
                this.store_settings();
            },
            cx,
        );

        let window = card(&t)
            .p(px(18.))
            .child(heading("Window"))
            .child(self.setting("sun", "Colours", "Dark or light.", theme))
            .child(self.setting(
                "down",
                "Close keeps Conn running",
                "It waits beside the clock. Limits stay on until you quit.",
                tray,
            ))
            .child(self.setting("window", "Stay on top", "Over other windows.", top))
            .child(self.setting(
                "startup",
                "Start when you sign in",
                "Starts hidden beside the clock, without administrator rights.",
                sign_in,
            ))
            .child(self.setting("overview", "Open on", "The first page shown.", first));

        let plans = self.plans.iter().enumerate().map(|(i, plan)| {
            let on = self.active_plan == Some(plan.id);
            let id = plan.id;
            button(
                &t,
                ("plan", i),
                if on { "check" } else { "plug" },
                plan.name.clone(),
                if on { Look::Main } else { Look::Quiet },
            )
            .h(px(36.))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.send(Command::PowerPlan(id));
                this.note("Changed the power plan");
                cx.notify();
            }))
        });
        let power = card(&t)
            .p(px(18.))
            .gap(px(10.))
            .child(heading("Power plan"))
            .child(div().flex().flex_wrap().gap(px(8.)).children(plans))
            .child(text(
                "Windows' own plans. ALL OFF or quitting Conn puts your old one back.",
                12.,
                t.t3,
            ));

        let small = |id: &'static str, glyph: &str, label: &'static str| {
            button(&t, id, glyph, label, Look::Quiet).h(px(36.))
        };
        let install = card(&t)
            .p(px(18.))
            .gap(px(10.))
            .child(heading("This PC"))
            .child(text(
                if self.installed {
                    "Conn is installed for you. Remove it from Windows' list of apps."
                } else {
                    "Copies Conn to your programs, with a Start menu entry. No administrator needed."
                },
                12.5,
                t.t2,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        small(
                            "install",
                            "download",
                            if self.installed { "Install again" } else { "Install" },
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.install();
                            cx.notify();
                        })),
                    )
                    .child(small("data", "folder", "Open Conn's folder").on_click(
                        cx.listener(|this, _, _, _cx| {
                            let folder = data_dir();
                            let _ = std::fs::create_dir_all(&folder);
                            this.show_path(&folder);
                        }),
                    )),
            )
            .child(text(
                format!(
                    "{} apps with saved values.",
                    self.saved.len()
                ),
                12.,
                t.t3,
            ));

        let sensor_on = self.settings.cpu_sensor;
        let use_it = self.on_off(
            "set-sensor",
            sensor_on,
            |this, on| {
                this.settings.cpu_sensor = on;
                this.send(Command::CpuSensor(on));
                this.store_settings();
            },
            cx,
        );
        let sensor = card(&t)
            .p(px(18.))
            .gap(px(10.))
            .child(heading("Processor temperature"))
            .child(text(
                "Needs the PawnIO driver, a separate signed driver. Anti-cheat may object to it.",
                12.5,
                t.t2,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        button(&t, "get-driver", "download", "Get the driver", Look::Quiet)
                            .h(px(36.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dialog = Some(Dialog::GetDriver);
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(use_it),
            )
            .child(text(self.sensor.words(), 12., t.t3));

        let configured = SOURCE.configured();
        let automatic = self.on_off(
            "set-update-auto",
            !self.settings.no_update_check,
            |this, on| {
                this.settings.no_update_check = !on;
                this.store_settings();
            },
            cx,
        );
        let beta = self.on_off(
            "set-update-beta",
            self.settings.beta,
            |this, on| {
                this.settings.beta = on;
                this.store_settings();
            },
            cx,
        );
        let available = match &self.update {
            updater::State::Available(release) => Some(release.clone()),
            _ => None,
        };
        let mut actions = div().flex().flex_wrap().gap(px(8.)).child(
            button(&t, "update-check", "undo", "Check now", Look::Quiet)
                .h(px(36.))
                .when(!configured, |el| el.opacity(0.4))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if configured {
                        this.update = updater::State::Checking;
                        this.send(Command::CheckUpdate {
                            beta: this.settings.beta,
                        });
                    }
                    cx.notify();
                })),
        );
        if let Some(release) = available {
            let version = release.version.clone();
            actions = actions
                .child(
                    button(&t, "update-install", "download", "Update now", Look::Main)
                        .h(px(36.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update = updater::State::Installing;
                            this.send(Command::InstallUpdate(release.clone()));
                            cx.notify();
                        })),
                )
                .child(
                    button(&t, "update-skip", "x", "Skip", Look::Quiet)
                        .h(px(36.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.settings.skipped.clone_from(&version);
                            this.update = updater::State::Idle;
                            this.store_settings();
                            cx.notify();
                        })),
                );
        }
        let line = |words: &'static str, control: AnyElement| {
            div()
                .flex()
                .items_center()
                .child(text(words, 13., t.t2).flex_1())
                .child(control)
        };
        let updates = card(&t)
            .p(px(18.))
            .gap(px(10.))
            .child(heading("Updates"))
            .child(text(
                if configured {
                    format!(
                        "You have {}. {}",
                        env!("CARGO_PKG_VERSION"),
                        self.update.words()
                    )
                } else {
                    format!(
                        "You have {}. Updates are not set up: no release is published yet.",
                        env!("CARGO_PKG_VERSION")
                    )
                },
                12.5,
                t.t2,
            ))
            .child(actions)
            .child(line("Check when Conn starts", automatic))
            .child(line("Include test versions", beta));

        div()
            .id("settings")
            .flex()
            .items_start()
            .size_full()
            .gap(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(12.))
                    .child(window)
                    .child(updates),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(400.))
                    .flex_none()
                    .gap(px(12.))
                    .child(sensor)
                    .child(power)
                    .child(install),
            )
            .into_any_element()
    }

    /// Open a web page in the user's browser.
    pub(super) fn open_link(&mut self, url: &str) {
        #[cfg(windows)]
        if !self.demo {
            crate::sys::open_link(url);
            return;
        }
        self.notice = Some(format!("Would open {url}"));
    }

    fn set_at_sign_in(&mut self, on: bool) {
        if self.demo {
            self.at_sign_in = on;
            return;
        }
        #[cfg(windows)]
        match crate::install::set_start_at_sign_in(on) {
            Ok(()) => self.at_sign_in = on,
            Err(e) => self.notice = Some(format!("Start at sign in: {e}")),
        }
    }

    fn install(&mut self) {
        if self.demo {
            self.installed = true;
            return;
        }
        #[cfg(windows)]
        match crate::install::install() {
            Ok(()) => {
                self.installed = true;
                self.notice = Some("Conn is installed. Find it in the Start menu.".to_owned());
            }
            Err(e) => self.notice = Some(format!("Install failed: {e}")),
        }
    }

    pub(super) fn show_path(&mut self, path: &std::path::Path) {
        #[cfg(windows)]
        if !self.demo {
            crate::sys::show_in_explorer(path);
            return;
        }
        self.notice = Some(format!("Would open {}", path.display()));
    }

    /// The page to open first, by the saved name.
    pub(super) fn first_page(name: &str) -> Option<Page> {
        Page::ALL
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(name))
    }
}

//! The window's own choices, the power plan and putting Conn on the PC.

use super::widgets::Mirror as _;
use conn_core::journal::data_dir;
use conn_core::saved;
use conn_core::update::SOURCE;
use gpui::{AnyElement, Context, Div, IntoElement, ParentElement, Styled, div, prelude::*, px};

/// Where to get help. Not set yet.
const WEBSITE: &str = "REPLACE_ME_WEBSITE";
const GUIDE: &str = include_str!("../../../../docs/CONN-APP.txt");

use super::lang;
use super::strip;
use super::widgets::{Look, Press as _, button, card, icon, strong, text};
use super::{Conn, Dialog, Page};
use crate::updater;
use crate::worker::Command;

/// The pages Conn can open on.
const FIRST: [&str; 4] = ["Overview", "Controls", "Processes", "Performance"];

/// Puts Windows' Task Manager back if Conn is gone or will not start. Run it
/// as administrator.
const RECOVERY: &str = "@echo off\r\n\
    rem Puts Windows' Task Manager back. Right click, Run as administrator.\r\n\
    reg delete \"HKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options\\taskmgr.exe\" /v Debugger /f\r\n\
    pause\r\n";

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
            .flex_rtl()
            .items_center()
            .gap(px(12.))
            .py(px(10.))
            .border_b_1()
            .border_color(t.line)
            .child(icon(glyph, 17., t.acct))
            .child(
                div()
                    .flex_rtl()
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
        #[cfg(windows)]
        let may_start = self.demo || crate::install::can_start_at_sign_in();
        #[cfg(not(windows))]
        let may_start = true;
        let sign_in = self.segments(
            "set-sign-in",
            &["Off", "On"],
            usize::from(self.at_sign_in),
            64.,
            may_start,
            |this, i| this.set_at_sign_in(i == 1),
            cx,
        );
        let first = if self.settings.reopen_page {
            FIRST.len()
        } else {
            FIRST
                .iter()
                .position(|n| *n == self.settings.start_page)
                .unwrap_or(0)
        };
        let names: Vec<&'static str> = FIRST.into_iter().chain(["Last"]).collect();
        let first = self.segments(
            "set-first",
            &names,
            first,
            80.,
            true,
            |this, i| {
                this.settings.reopen_page = i == FIRST.len();
                if let Some(page) = FIRST.get(i) {
                    this.settings.start_page = (*page).to_owned();
                }
                this.store_settings();
            },
            cx,
        );
        let top_menu = self.on_off(
            "set-nav-top",
            self.settings.nav_top,
            |this, on| {
                this.settings.nav_top = on;
                this.store_settings();
            },
            cx,
        );
        let escape = self.on_off(
            "set-esc",
            self.settings.esc_hides,
            |this, on| {
                this.settings.esc_hides = on;
                this.store_settings();
            },
            cx,
        );
        let glass = self.on_off(
            "set-glass",
            !self.settings.no_glass,
            |this, on| {
                this.settings.no_glass = !on;
                this.backdrop_changed = true;
                this.store_settings();
            },
            cx,
        );
        let font = self.segments(
            "set-font",
            &["Figtree", "Segoe UI"],
            usize::from(self.settings.font == "Segoe UI"),
            80.,
            true,
            |this, i| {
                this.settings.font = if i == 1 { "Segoe UI" } else { "" }.to_owned();
                this.strips_changed = true;
                this.store_settings();
            },
            cx,
        );
        let icon_shown = self.on_off(
            "set-tray-shown",
            !self.settings.tray_hidden,
            |this, on| {
                this.settings.tray_hidden = !on;
                #[cfg(windows)]
                if !this.demo {
                    crate::tray::visible(on);
                }
                this.store_settings();
            },
            cx,
        );
        let critical = self.segments(
            "set-critical",
            &["Off", "90%", "95%", "99%"],
            match self.settings.warn_critical {
                90 => 1,
                95 => 2,
                99 => 3,
                _ => 0,
            },
            52.,
            true,
            |this, i| {
                this.settings.warn_critical = [0, 90, 95, 99][i.min(3)];
                this.store_settings();
            },
            cx,
        );
        let see = self.segments(
            "set-mini-see",
            &["100%", "80%", "60%", "40%"],
            match self.settings.monitor_opacity {
                80 => 1,
                60 => 2,
                40 => 3,
                _ => 0,
            },
            52.,
            true,
            |this, i| {
                this.settings.monitor_opacity = [0, 80, 60, 40][i.min(3)];
                this.store_settings();
            },
            cx,
        );
        let through = self.on_off(
            "set-mini-through",
            self.settings.monitor_through,
            |this, on| {
                this.settings.monitor_through = on;
                this.store_settings();
            },
            cx,
        );
        let one_row = self.on_off(
            "set-mini-row",
            self.settings.monitor_strip,
            |this, on| {
                this.settings.monitor_strip = on;
                this.store_settings();
            },
            cx,
        );
        let mini_readings = div()
            .flex_rtl()
            .flex_wrap()
            .gap(px(6.))
            .children(
                super::mini::ordered(&self.settings.monitor_order)
                    .into_iter()
                    .enumerate()
                    .map(|(i, (name, _))| {
                        let on = !self.settings.monitor_off.split(',').any(|n| n == name);
                        let chip = div()
                            .id(("mini-reading", i))
                            .h(px(28.))
                            .px(px(9.))
                            .flex_rtl()
                            .items_center()
                            .rounded(px(14.))
                            .border_1()
                            .border_color(if on { t.acc } else { t.line })
                            .cursor_pointer()
                            .child(text(name, 12., if on { t.t1 } else { t.t3 }))
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.settings.monitor_off =
                                    super::processes::toggled(&this.settings.monitor_off, name, on);
                                this.store_settings();
                                cx.notify();
                            }));
                        // Every reading but the first can move towards the top.
                        let up = (i > 0).then(|| {
                            div()
                                .id(("mini-up", i))
                                .p(px(3.))
                                .cursor_pointer()
                                .child(icon("upload", 12., t.t3))
                                .on_press(cx.listener(move |this, _, _, cx| {
                                    let mut names: Vec<&str> =
                                        super::mini::ordered(&this.settings.monitor_order)
                                            .iter()
                                            .map(|(n, _)| *n)
                                            .collect();
                                    names.swap(i, i - 1);
                                    this.settings.monitor_order = names.join(",");
                                    this.store_settings();
                                    cx.notify();
                                }))
                        });
                        div().flex_rtl().items_center().child(chip).children(up)
                    }),
            )
            .into_any_element();
        let width = self.choice(
            "set-mini-width",
            &["Narrow", "Normal", "Wide"],
            &[1, 0, 2],
            self.settings.monitor_width,
            |this, v| this.settings.monitor_width = v,
            cx,
        );
        let above = self.on_off(
            "set-mini-above",
            !self.settings.monitor_below,
            |this, on| {
                this.settings.monitor_below = !on;
                this.store_settings();
            },
            cx,
        );
        let names = self.on_off(
            "set-mini-names",
            !self.settings.monitor_bare,
            |this, on| {
                this.settings.monitor_bare = !on;
                this.store_settings();
            },
            cx,
        );
        const PACES: [&str; 4] = ["Same", "2 s", "5 s", "10 s"];
        let tray_pace = self.choice(
            "set-pace-tray",
            &PACES,
            &[0, 2, 5, 10],
            self.settings.every_tray,
            |this, v| this.settings.every_tray = v,
            cx,
        );
        let min_pace = self.choice(
            "set-pace-min",
            &PACES,
            &[0, 2, 5, 10],
            self.settings.every_min,
            |this, v| this.settings.every_min = v,
            cx,
        );
        let click = self.choice(
            "set-tray-click",
            &["Conn", "Panel"],
            &[0, 1],
            u32::from(self.settings.tray_panel),
            |this, v| this.settings.tray_panel = v == 1,
            cx,
        );
        let ink = self.choice(
            "set-strip-ink",
            &["Theme", "White", "Green", "Blue"],
            &[0, 1, 2, 3],
            self.settings.strip_ink,
            |this, v| this.settings.strip_ink = v,
            cx,
        );
        let decimals = self.on_off(
            "set-strip-decimals",
            self.settings.strip_decimals,
            |this, on| {
                this.settings.strip_decimals = on;
                this.store_settings();
            },
            cx,
        );
        let most = self.choice(
            "set-strip-most",
            &["All", "2", "3"],
            &[0, 2, 3],
            self.settings.strip_max,
            |this, v| this.settings.strip_max = v,
            cx,
        );
        let strip_readings = div().flex_rtl().gap(px(6.)).children(
            ["CPU", "GPU", "RAM", "Net"]
                .into_iter()
                .enumerate()
                .map(|(i, name)| {
                    let on = !self.settings.strip_off.split(',').any(|n| n == name);
                    div()
                        .id(("strip-reading", i))
                        .h(px(28.))
                        .px(px(9.))
                        .flex_rtl()
                        .items_center()
                        .rounded(px(14.))
                        .border_1()
                        .border_color(if on { t.acc } else { t.line })
                        .cursor_pointer()
                        .child(text(name, 12., if on { t.t1 } else { t.t3 }))
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.settings.strip_off =
                                super::processes::toggled(&this.settings.strip_off, name, on);
                            this.store_settings();
                            cx.notify();
                        }))
                }),
        );
        // The monitors as they look now, so each choice shows at once.
        let (wide, high) = super::strip::extent(self);
        let strip_preview = div()
            .flex_rtl()
            .w(px(wide))
            .h(px(high))
            .px(px(10.))
            .py(px(2.))
            .bg(t.solid)
            .border_1()
            .border_color(t.line)
            .child(super::strip::body(self));
        let mini_preview = div()
            .flex_rtl()
            .flex_col()
            .w(px(270.))
            .px(px(12.))
            .py(px(6.))
            .rounded(px(10.))
            .bg(t.solid)
            .border_1()
            .border_color(t.line)
            .children(
                super::mini::ordered(&self.settings.monitor_order)
                    .into_iter()
                    .filter(|(name, _)| !self.settings.monitor_off.split(',').any(|n| n == *name))
                    .map(|(_, m)| super::mini::line(self, m, 1.0)),
            );
        let strip_accent = self.on_off(
            "set-strip-accent",
            self.settings.strip_accent,
            |this, on| {
                this.settings.strip_accent = on;
                this.store_settings();
            },
            cx,
        );
        let strip_small = self.on_off(
            "set-strip-small",
            self.settings.strip_small,
            |this, on| {
                this.settings.strip_small = on;
                this.strips_changed = true;
                this.store_settings();
            },
            cx,
        );
        let strip_every = self.on_off(
            "set-strip-every",
            self.settings.strip_every,
            |this, on| {
                this.settings.strip_every = on;
                this.strips_changed = true;
                this.store_settings();
            },
            cx,
        );

        let sizes = self.segments(
            "set-sizes",
            &["1024", "1000", "GiB"],
            if self.settings.decimal {
                1
            } else if self.settings.iec {
                2
            } else {
                0
            },
            62.,
            true,
            |this, i| {
                this.settings.decimal = i == 1;
                this.settings.iec = i == 2;
                this.apply_units();
            },
            cx,
        );
        let text_size = self.segments(
            "set-text",
            &["Small", "Normal", "Large"],
            match self.settings.text_size {
                90 => 0,
                110 => 2,
                _ => 1,
            },
            70.,
            true,
            |this, i| {
                this.settings.text_size = [90, 100, 110][i];
                super::widgets::set_text_size(this.settings.text_size);
                this.store_settings();
            },
            cx,
        );
        let motion = self.segments(
            "set-motion",
            &["Live", "Calm"],
            usize::from(self.settings.still),
            70.,
            true,
            |this, i| {
                this.settings.still = i == 1;
                this.store_settings();
            },
            cx,
        );
        let every = self.segments(
            "set-every",
            &["1 s", "2 s", "5 s"],
            match self.settings.every {
                2 => 1,
                5 => 2,
                _ => 0,
            },
            56.,
            true,
            |this, i| {
                this.settings.every = [1, 2, 5][i];
                this.pace = this.settings.every;
                this.send(Command::Rate(this.settings.every));
                this.store_settings();
            },
            cx,
        );
        const LEVELS: [u32; 3] = [80, 90, 95];
        const HOLDS: [u32; 3] = [15, 30, 60];
        let at = |list: [u32; 3], value: u32| list.iter().position(|v| *v == value).unwrap_or(1);
        let warn_cpu = self.segments(
            "set-warn-cpu",
            &["80%", "90%", "95%"],
            at(LEVELS, self.settings.warn_cpu),
            56.,
            true,
            |this, i| {
                this.settings.warn_cpu = LEVELS[i];
                this.apply_warnings();
                this.store_settings();
            },
            cx,
        );
        let warn_ram = self.segments(
            "set-warn-ram",
            &["80%", "90%", "95%"],
            at(LEVELS, self.settings.warn_ram),
            56.,
            true,
            |this, i| {
                this.settings.warn_ram = LEVELS[i];
                this.apply_warnings();
                this.store_settings();
            },
            cx,
        );
        let warn_hold = self.segments(
            "set-warn-hold",
            &["15 s", "30 s", "60 s"],
            at(HOLDS, self.settings.warn_hold),
            56.,
            true,
            |this, i| {
                this.settings.warn_hold = HOLDS[i];
                this.apply_warnings();
                this.store_settings();
            },
            cx,
        );
        let keys = button(
            &t,
            "set-keys",
            "bolt",
            format!(
                "Ctrl+Alt+{}",
                if self.settings.hotkey_key.is_empty() {
                    "C"
                } else {
                    &self.settings.hotkey_key
                }
            ),
            Look::Quiet,
        )
        .h(px(36.))
        .on_press(cx.listener(|this, _, _, cx| {
            this.dialog = Some(Dialog::Hotkey);
            cx.notify();
        }))
        .into_any_element();
        let speeds = self.segments(
            "set-bits",
            &["Bytes", "Bits"],
            usize::from(self.settings.bits),
            70.,
            true,
            |this, i| {
                this.settings.bits = i == 1;
                this.apply_units();
            },
            cx,
        );
        let alerts = self.on_off(
            "set-alerts",
            self.settings.alerts,
            |this, on| {
                this.settings.alerts = on;
                this.store_settings();
            },
            cx,
        );
        let hotkey = self.on_off(
            "set-hotkey",
            self.settings.hotkey,
            |this, on| {
                this.settings.hotkey = on;
                #[cfg(windows)]
                if !this.demo {
                    crate::tray::hotkey(on, &this.settings.hotkey_key);
                }
                this.store_settings();
            },
            cx,
        );
        let soft_cores = self.on_off(
            "set-cpu-sets",
            self.settings.cpu_sets,
            |this, on| {
                this.settings.cpu_sets = on;
                this.send(Command::CpuSets(on));
                this.store_settings();
            },
            cx,
        );
        let guard = self.on_off(
            "set-guard",
            !self.settings.guard_off,
            |this, on| this.ask_guard(on),
            cx,
        );
        let ai = self.on_off(
            "set-ai",
            self.settings.ai_access,
            |this, on| {
                this.settings.ai_access = on;
                this.store_settings();
            },
            cx,
        );
        let copy = button(&t, "set-ai-copy", "file", "Copy setup", Look::Quiet)
            .h(px(36.))
            .on_press(cx.listener(|this, _, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(crate::mcp::setup()));
                this.notice = Some("Setup copied. Paste it into your assistant.".to_owned());
                cx.notify();
            }))
            .into_any_element();
        let assistant = card(&t)
            .p(px(18.))
            .child(heading("AI access"))
            .child(self.setting(
                "bolt",
                "Let an assistant read",
                "Read only. No paths, users, command lines or addresses.",
                ai,
            ))
            .child(self.setting("file", "Set it up", "For assistants that use MCP.", copy));

        let part = |id: &'static str, glyph: &str, label: &'static str, on: bool| {
            button(&t, id, glyph, label, Look::Quiet)
                .h(px(36.))
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.send(Command::Helper(Some(on)));
                    cx.notify();
                }))
        };
        let service = card(&t)
            .p(px(18.))
            .gap(px(10.))
            .child(heading("Background service"))
            .child(text(
                "Shows each app's network use and drive health without running Conn as administrator. It only reads, answers only you and only this Conn.",
                12.5,
                t.t2,
            ))
            .child(text(
                match self.helper {
                    Some(true) => "Installed and running.",
                    Some(false) => "Installed, not running.",
                    None => "Not installed.",
                },
                12.,
                t.t3,
            ))
            .child(
                div()
                    .flex_rtl()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(part(
                        "helper-on",
                        "download",
                        if self.helper.is_some() {
                            "Repair or update"
                        } else {
                            "Install"
                        },
                        true,
                    ))
                    .when(self.helper.is_some(), |el| {
                        el.child(part("helper-off", "trash", "Remove", false))
                    }),
            );

        let now = strip::STYLES
            .iter()
            .position(|s| *s == self.settings.strip)
            .map_or(0, |i| i + 1);
        let styles: Vec<&'static str> = std::iter::once("Off").chain(strip::STYLES).collect();
        let strip_style = self.segments(
            "set-strip",
            &styles,
            now,
            59.,
            true,
            |this, i| {
                this.settings.strip = i
                    .checked_sub(1)
                    .map_or_else(String::new, |i| strip::STYLES[i].to_owned());
                this.store_settings();
                this.strips_changed = true;
            },
            cx,
        );
        let strip_side = self.segments(
            "set-strip-side",
            &["By the clock", "Left end"],
            usize::from(self.settings.strip_left),
            104.,
            true,
            |this, i| {
                this.settings.strip_left = i == 1;
                this.store_settings();
            },
            cx,
        );
        let taskbar = card(&t)
            .p(px(18.))
            .gap(px(10.))
            .child(heading("Taskbar monitor"))
            .child(text("Live readings on the taskbar.", 12.5, t.t2))
            .child(div().flex_rtl().flex_wrap().child(strip_style))
            .child(div().flex_rtl().child(strip_side))
            .child(div().flex_rtl().child(strip_preview))
            .child(strip_readings)
            .child(self.setting("sun", "Colour", "Of the numbers.", ink))
            .child(self.setting("gauge", "One decimal", "In percents.", decimals))
            .child(self.setting("layers", "Most shown", "The rest are counted.", most))
            .child(self.setting(
                "window",
                "Every screen",
                "Or only the main one.",
                strip_every,
            ))
            .child(self.setting(
                "layers",
                "Compact",
                "Lower, for a small taskbar.",
                strip_small,
            ))
            .child(self.setting(
                "sun",
                "Accent words",
                "Readings in Conn's colour.",
                strip_accent,
            ));

        let chosen = self.settings.language.clone();
        let chips = std::iter::once(("", "Windows"))
            .chain(lang::LANGUAGES)
            .map(|(code, name)| (code.to_owned(), name.to_owned()))
            .chain(lang::added())
            .enumerate()
            .map(|(i, (code, name))| {
                let on = chosen == code;
                div()
                    .id(("language", i))
                    .h(px(28.))
                    .px(px(10.))
                    .flex_rtl()
                    .items_center()
                    .rounded(px(14.))
                    .border_1()
                    .border_color(if on { t.acc } else { t.line })
                    .cursor_pointer()
                    .child(text(name, 12.5, if on { t.t1 } else { t.t3 }))
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.settings.language = code.clone();
                        this.apply_language();
                        this.store_settings();
                        cx.notify();
                    }))
            });
        let language = card(&t)
            .p(px(18.))
            .gap(px(10.))
            .child(heading("Language"))
            .child(div().flex_rtl().flex_wrap().gap(px(6.)).children(chips))
            .child(text(
                "Longer explanations stay English. A file in Conn's lang folder can add a language.",
                12.,
                t.t3,
            ))
            .child(
                div().flex_rtl().child(
                    button(
                        &t,
                        "words",
                        "download",
                        "Save the words to edit",
                        Look::Quiet,
                    )
                    .h(px(36.))
                    .on_press(cx.listener(|this, _, _, cx| {
                        let code = match this.settings.language.as_str() {
                            "" => "en",
                            chosen => chosen,
                        };
                        let words = lang::template(code);
                        this.save_document(&format!("conn-words-{code}.txt"), &words);
                        cx.notify();
                    })),
                ),
            );

        let monitor = button(&t, "set-mini", "window", "Open", Look::Quiet)
            .h(px(36.))
            .on_press(cx.listener(|this, _, _, cx| {
                this.open_mini(cx);
            }))
            .into_any_element();

        let heat = self.settings.heat;
        let tint = self.segments(
            "set-heat",
            &["Off", "On"],
            usize::from(heat),
            60.,
            true,
            |this, i| {
                this.settings.heat = i == 1;
                this.store_settings();
            },
            cx,
        );
        const LOOKS: [&str; 6] = ["Logo", "CPU", "Memory", "Graph", "Shares", "Runner"];
        let look = LOOKS
            .iter()
            .position(|l| *l == self.settings.tray_look)
            .unwrap_or(0);
        let icon_look = self.segments(
            "set-tray-look",
            &LOOKS,
            look,
            58.,
            true,
            |this, i| {
                this.settings.tray_look = LOOKS[i].to_owned();
                this.store_settings();
            },
            cx,
        );
        // Windows' own per program setting, read when a program starts.
        let own = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let drawn = self
            .card_choices
            .get(&own.to_lowercase())
            .copied()
            .unwrap_or(0)
            .min(2);
        let draw_card = (self.cards > 1).then(|| {
            self.segments(
                "set-own-card",
                &["Windows", "Save power", "Fast card"],
                drawn,
                96.,
                true,
                move |this, i| {
                    this.send(Command::GpuChoice {
                        path: own.clone(),
                        choice: i,
                    });
                    this.note("Changed which graphics card Conn draws on");
                },
                cx,
            )
        });
        let movement = self.on_off(
            "set-movement",
            !self.settings.no_motion,
            |this, on| {
                this.settings.no_motion = !on;
                super::theme::set_motion(on);
                this.store_settings();
            },
            cx,
        );
        let window_movement = self.on_off(
            "set-window-movement",
            !self.settings.no_window_motion,
            |this, on| {
                this.settings.no_window_motion = !on;
                #[cfg(windows)]
                if !this.demo {
                    crate::sys::set_window_motion(on);
                }
                this.store_settings();
            },
            cx,
        );
        let software = self.on_off(
            "set-software",
            self.settings.software_drawing,
            |this, on| {
                this.settings.software_drawing = on;
                this.store_settings();
            },
            cx,
        );
        let bands = div()
            .flex_rtl()
            .gap(px(6.))
            .children(
                [
                    ("cards", "Readings"),
                    ("chart", "Graph and power"),
                    ("apps", "Busiest apps"),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (band, name))| {
                    let on = !self.settings.overview_off.split(',').any(|b| b == band);
                    div()
                        .id(("band", i))
                        .h(px(28.))
                        .px(px(10.))
                        .flex_rtl()
                        .items_center()
                        .rounded(px(14.))
                        .border_1()
                        .border_color(if on { t.acc } else { t.line })
                        .cursor_pointer()
                        .child(text(name, 12., if on { t.t1 } else { t.t3 }))
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.settings.overview_off =
                                super::processes::toggled(&this.settings.overview_off, band, on);
                            this.store_settings();
                            cx.notify();
                        }))
                }),
            )
            .into_any_element();
        let card_now = match self.settings.cards.as_str() {
            "small" => 0,
            "large" => 2,
            _ => 1,
        };
        let cards_size = self.segments(
            "card-size",
            &["Small", "Normal", "Large"],
            card_now,
            72.,
            true,
            |this, i| {
                this.settings.cards = ["small", "", "large"][i.min(2)].to_owned();
                this.store_settings();
            },
            cx,
        );
        let status = self.on_off(
            "set-status",
            !self.settings.no_status,
            |this, on| {
                this.settings.no_status = !on;
                this.store_settings();
            },
            cx,
        );
        let window = card(&t)
            .p(px(18.))
            .child(heading("Window"))
            .child(self.setting("overview", "Overview shows", "Its parts.", bands))
            .child(self.setting("overview", "Overview cards", "Their height.", cards_size))
            .child(self.setting(
                "gauge",
                "Status bar",
                "Readings along the bottom of the other pages.",
                status,
            ))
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
                if may_start {
                    "Starts hidden beside the clock."
                } else {
                    "Install Conn first. Only a copy in Program Files can start with Windows."
                },
                sign_in,
            ))
            .child(self.setting("overview", "Open on", "The first page shown.", first))
            .child(self.setting("window", "Text size", "All words in the window.", text_size))
            .child(self.setting("gauge", "Graphs", "Calm redraws less.", motion))
            .child(self.setting(
                "layers",
                "Animations",
                "Pages, dialogs and the menu.",
                movement,
            ))
            .child(self.setting(
                "window",
                "Window animation",
                "Windows' fade when it opens or closes.",
                window_movement,
            ))
            .child(self.setting("layers", "Tint busy cells", "In Processes.", tint))
            .children(draw_card.map(|choice| {
                self.setting(
                    "gpu",
                    "Conn draws on",
                    "Takes effect when Conn restarts.",
                    choice,
                )
            }))
            .child(self.setting(
                "cpu",
                "Draw without a card",
                "Uses the processor. Takes effect when Conn restarts.",
                software,
            ))
            .child(self.setting(
                "window",
                "Icon beside the clock",
                "Shown or not.",
                icon_shown,
            ))
            .child(div().flex_rtl().py(px(8.)).child(icon_look))
            .child(self.setting(
                "layers",
                "Menu along the top",
                "Instead of the side.",
                top_menu,
            ))
            .child(self.setting(
                "x",
                "Esc hides the window",
                "When nothing else is open.",
                escape,
            ))
            .child(self.setting(
                "moon",
                "Frosted glass",
                "Blurs what is behind. Needs Windows transparency effects.",
                glass,
            ))
            .child(self.setting("file", "Font", "All words in the window.", font));

        let readings = card(&t)
            .p(px(18.))
            .child(heading("Monitoring"))
            .child(self.setting(
                "window",
                "Small monitor",
                "A little window that stays on top.",
                monitor,
            ))
            .child(self.setting("moon", "Its opacity", "How solid it looks.", see))
            .child(self.setting(
                "lock",
                "Clicks pass through",
                "Switch off here to move it again.",
                through,
            ))
            .child(self.setting("layers", "In one row", "A thin bar.", one_row))
            .child(self.setting("window", "Its width", "Narrow to wide.", width))
            .child(self.setting("upload", "Stays on top", "Over other windows.", above))
            .child(self.setting("file", "Reading names", "Beside each graph.", names))
            .child(div().flex_rtl().py(px(8.)).child(mini_readings))
            .child(div().flex_rtl().pb(px(8.)).child(mini_preview))
            .child(self.setting(
                "window",
                "A click by the clock",
                "Opens Conn, or a small panel.",
                click,
            ))
            .child(self.setting("down", "Read in the tray", "Seconds between.", tray_pace))
            .child(self.setting("down", "Read minimized", "Seconds between.", min_pace))
            .child(self.setting(
                "alert",
                "Warn when nearly full",
                "A Windows notice when CPU or memory stays high.",
                alerts,
            ))
            .child(self.setting(
                "shield",
                "Hang guard",
                "Lets go by itself if the PC hangs or runs out of memory.",
                guard,
            ))
            .child(self.setting(
                "cpu",
                "Choose cores with CPU Sets",
                "A preference Windows may overrule. Off holds programs to their cores.",
                soft_cores,
            ))
            .child(self.setting(
                "bolt",
                "Keys that show Conn",
                "From anywhere. Press again to hide it.",
                hotkey,
            ))
            .child(self.setting("bolt", "Which keys", "Click, then press them.", keys))
            .child(self.setting(
                "alert",
                "Critical at",
                "A red icon and a second notice.",
                critical,
            ))
            .child(self.setting(
                "alert",
                "Warn for CPU at",
                "Nearly full means this.",
                warn_cpu,
            ))
            .child(self.setting(
                "alert",
                "Warn for memory at",
                "Nearly full means this.",
                warn_ram,
            ))
            .child(self.setting(
                "hourglass",
                "After",
                "How long it must stay there.",
                warn_hold,
            ))
            .child(self.setting("history", "Full reading every", "Longer uses less.", every))
            .child(self.setting("disk", "Sizes", "1 GB as 1024 MB or 1000 MB.", sizes))
            .child(self.setting("net", "Network speed", "In bytes or bits.", speeds));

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
            .on_press(cx.listener(move |this, _, _, cx| {
                this.send(Command::PowerPlan(id));
                this.note("Changed the power plan");
                cx.notify();
            }))
        });
        let steps = self.card_power.map(|card_power| {
            card_power
                .steps()
                .into_iter()
                .map(|(percent, mw)| {
                    let on = card_power.now == mw;
                    let label = if percent == 100 {
                        format!("Default, {} W", mw / 1000)
                    } else {
                        format!("{percent}%, {} W", mw / 1000)
                    };
                    button(
                        &t,
                        ("card-power", percent as usize),
                        if on { "check" } else { "bolt" },
                        label,
                        if on { Look::Main } else { Look::Quiet },
                    )
                    .h(px(36.))
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.send(Command::GpuPower((percent < 100).then_some(mw)));
                        this.note("Changed the graphics power limit");
                        cx.notify();
                    }))
                })
                .collect::<Vec<_>>()
        });
        let ceilings = self.cpu_ceiling.map(|now| {
            [100u32, 80, 60, 40].into_iter().map(move |percent| {
                let on = now == percent;
                let label = if percent == 100 {
                    "Full speed".to_owned()
                } else {
                    format!("{percent}%")
                };
                (percent, on, label)
            })
        });
        let ceilings = ceilings.map(|steps| {
            steps
                .map(|(percent, on, label)| {
                    button(
                        &t,
                        ("ceiling", percent as usize),
                        if on { "check" } else { "cpu" },
                        label,
                        if on { Look::Main } else { Look::Quiet },
                    )
                    .h(px(36.))
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.send(Command::CpuCeiling((percent < 100).then_some(percent)));
                        this.note("Changed the processor ceiling");
                        cx.notify();
                    }))
                })
                .collect::<Vec<_>>()
        });
        let power = card(&t)
            .p(px(18.))
            .gap(px(10.))
            .child(heading("Power plan"))
            .child(div().flex_rtl().flex_wrap().gap(px(8.)).children(plans))
            .child(text(
                "Windows' own plans. ALL OFF or quitting Conn puts your old one back.",
                12.,
                t.t3,
            ))
            .when_some(ceilings, |el, ceilings| {
                el.child(heading("Processor ceiling"))
                    .child(div().flex_rtl().flex_wrap().gap(px(8.)).children(ceilings))
                    .child(text(
                        "Slows the whole processor, in the plan in use. ALL OFF puts it back.",
                        12.,
                        t.t3,
                    ))
            })
            .when_some(steps, |el, steps| {
                // Read back from the card, so a refused change shows as none.
                let watts = self.card_power.map_or(0, |c| c.now / 1000);
                el.child(heading("Graphics card power"))
                    .child(div().flex_rtl().flex_wrap().gap(px(8.)).children(steps))
                    .child(text(
                        format!(
                            "Caps the watts of an NVIDIA card, never above its default. Needs \
                             administrator. The card says its limit is now {watts} W."
                        ),
                        12.,
                        t.t3,
                    ))
            });

        let small = |id: &'static str, glyph: &str, label: &'static str| {
            button(&t, id, glyph, label, Look::Quiet).h(px(36.))
        };
        let install =
            card(&t)
                .p(px(18.))
                .gap(px(10.))
                .child(heading("This PC"))
                .child(text(
                    if self.installed {
                        "Conn is installed. Remove it from Windows' list of apps."
                    } else {
                        "Copies Conn to Program Files for all users, with a Start menu entry."
                    },
                    12.5,
                    t.t2,
                ))
                .child(
                    div()
                        .flex_rtl()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            small(
                                "install",
                                "download",
                                if self.installed {
                                    "Install again"
                                } else {
                                    "Install"
                                },
                            )
                            .on_press(cx.listener(|this, _, _, cx| {
                                this.install();
                                cx.notify();
                            })),
                        )
                        .child(
                            small("remove-parts", "x_box", "Remove system parts").on_press(
                                cx.listener(|this, _, _, cx| {
                                    this.dialog = Some(Dialog::RemoveParts);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(small("data", "folder", "Open Conn's folder").on_press(
                            cx.listener(|this, _, _, _cx| {
                                let folder = data_dir();
                                let _ = std::fs::create_dir_all(&folder);
                                this.show_path(&folder);
                            }),
                        )),
                )
                .child(text(
                    format!("{} apps with saved values.", self.saved.len()),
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
                    .flex_rtl()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        button(&t, "get-driver", "download", "Get the driver", Look::Quiet)
                            .h(px(36.))
                            .on_press(cx.listener(|this, _, _, cx| {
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
        let mut actions = div().flex_rtl().flex_wrap().gap(px(8.)).child(
            button(&t, "update-check", "undo", "Check now", Look::Quiet)
                .h(px(36.))
                .when(!configured, |el| el.opacity(0.4))
                .on_press(cx.listener(move |this, _, _, cx| {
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
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.update = updater::State::Installing;
                            this.send(Command::InstallUpdate(release.clone()));
                            cx.notify();
                        })),
                )
                .child(
                    button(&t, "update-skip", "x", "Skip", Look::Quiet)
                        .h(px(36.))
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.settings.skipped.clone_from(&version);
                            this.update = updater::State::Idle;
                            this.store_settings();
                            cx.notify();
                        })),
                );
        }
        let line = |words: &'static str, control: AnyElement| {
            div()
                .flex_rtl()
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

        let taskmgr = self.taskmgr_card(cx);
        let backup = card(&t)
            .p(px(18.))
            .gap(px(10.))
            .child(heading("Your settings"))
            .child(text(
                "Settings and saved values, as conn-settings.txt in Documents.",
                12.5,
                t.t2,
            ))
            .child(
                div()
                    .flex_rtl()
                    .gap(px(8.))
                    .child(small("backup", "upload", "Export").on_press(cx.listener(
                        |this, _, _, cx| {
                            this.export_settings();
                            cx.notify();
                        },
                    )))
                    .child(small("restore", "download", "Import").on_press(cx.listener(
                        |this, _, _, cx| {
                            this.import_settings();
                            cx.notify();
                        },
                    ))),
            );
        let about = card(&t)
            .p(px(18.))
            .gap(px(10.))
            .child(heading("About"))
            .child(text(
                format!(
                    "Conn {}, MIT licence. No usage tracking and no crash reports.",
                    env!("CARGO_PKG_VERSION")
                ),
                12.5,
                t.t2,
            ))
            .child(div().flex_rtl().child(
                small("diagnostics", "save", "Copy a diagnostic summary").on_press(cx.listener(
                    |this, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(this.diagnostics()));
                        this.notice = Some(
                            "Copied. It names no files, apps or people, so it is safe to share."
                                .to_owned(),
                        );
                        cx.notify();
                    },
                )),
            ))
            .child(
                div()
                    .flex_rtl()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        small("source", "star", "Project page").on_press(cx.listener(
                            |this, _, _, cx| {
                                this.open_link("https://github.com/JasonPieterK/conn");
                                cx.notify();
                            },
                        )),
                    )
                    .child(small("guide", "file", "User guide").on_press(cx.listener(
                        |this, _, _, cx| {
                            this.save_document("conn-guide.txt", GUIDE);
                            cx.notify();
                        },
                    )))
                    .child(
                        small("report", "cpu", "Hardware report").on_press(cx.listener(
                            |this, _, _, cx| {
                                let report = this.hardware_report();
                                this.save_document("conn-hardware.txt", &report);
                                cx.notify();
                            },
                        )),
                    )
                    .child(small("log", "folder", "Log").on_press(cx.listener(
                        |this, _, _, _cx| {
                            let folder = data_dir();
                            let _ = std::fs::create_dir_all(&folder);
                            this.show_path(&folder);
                        },
                    )))
                    .child(
                        small("website", "net", "Website and support").on_press(cx.listener(
                            |this, _, _, cx| {
                                if WEBSITE.starts_with("https://") {
                                    this.open_link(WEBSITE);
                                } else {
                                    this.notice = Some("Conn has no website yet.".to_owned());
                                }
                                cx.notify();
                            },
                        )),
                    ),
            );

        let cards = div()
            .id("settings")
            .flex_rtl()
            .items_start()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .flex_rtl()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(12.))
                    .children(self.wanted("window colour color theme dark light close tray sign in start top open page text size graphs motion tint heat icon clock").then_some(window))
                    .children(self.wanted("language bahasa translate words").then_some(language))
                    .children(self.wanted("monitoring monitor warn alert hang guard keys shortcut hotkey refresh units memory processor warning").then_some(readings))
                    .children(self.wanted("update updates version beta release").then_some(updates)),
            )
            .child(
                div()
                    .flex_rtl()
                    .flex_col()
                    .w(px(400.))
                    .flex_none()
                    .gap(px(12.))
                    .children(self.wanted("processor temperature sensor driver pawnio").then_some(sensor))
                    .children(self.wanted("ai assistant access mcp").then_some(assistant))
                    .children(self.wanted("background service network drive health").then_some(service))
                    .children(self.wanted("taskbar monitor readings style").then_some(taskbar))
                    .children(self.wanted("power plan processor ceiling graphics card watts").then_some(power))
                    .children(self.wanted("this pc install uninstall remove").then_some(install))
                    .children(self.wanted("task manager replace ctrl shift esc recovery").then_some(taskmgr))
                    .children(self.wanted("your settings backup export import reset").then_some(backup))
                    .children(self.wanted("about help guide hardware report log website licence support").then_some(about)),
            );
        div()
            .flex_rtl()
            .flex_col()
            .size_full()
            .gap(px(10.))
            .child(div().flex_rtl().child(self.search_box("Search settings")))
            .child(cards)
            .into_any_element()
    }

    /// Whether a card about these things matches the search.
    fn wanted(&self, about: &str) -> bool {
        let typed = self.filter.to_lowercase();
        typed.split_whitespace().all(|word| about.contains(word))
    }

    fn apply_units(&mut self) {
        let s = &self.settings;
        super::widgets::set_units(s.decimal, s.bits, s.iec);
        self.store_settings();
    }

    fn taskmgr_card(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let on = self.replaces_taskmgr;
        let switch = self.on_off("set-taskmgr", on, |this, on| this.set_taskmgr(on), cx);
        card(&t)
            .p(px(18.))
            .gap(px(10.))
            .child(strong("Task Manager", 16., t.t1))
            .child(text(
                "Ctrl+Shift+Esc and Task Manager's menu entries open Conn. Needs administrator, and \
                 puts a copy of Conn in Program Files. Some antivirus programs warn about this.",
                12.5,
                t.t2,
            ))
            .child(
                div()
                    .flex_rtl()
                    .items_center()
                    .child(
                        button(&t, "windows-one", "window", "Open Windows' one", Look::Quiet)
                            .h(px(36.))
                            .on_press(cx.listener(|this, _, _, cx| {
                                this.open_windows_taskmgr();
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(switch),
            )
            .child(
                div().flex_rtl().child(
                    button(&t, "taskmgr-recover", "save", "Save a recovery file", Look::Quiet)
                        .h(px(36.))
                        .on_press(cx.listener(|this, _, _, cx| {
                            this.save_document("Restore Task Manager.cmd", RECOVERY);
                            cx.notify();
                        })),
                ),
            )
    }

    /// A row of choices that sets one number.
    fn choice(
        &self,
        id: &'static str,
        labels: &[&'static str],
        values: &'static [u32],
        now: u32,
        set: fn(&mut Conn, u32),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.segments(
            id,
            labels,
            values.iter().position(|v| *v == now).unwrap_or(0),
            62.,
            true,
            move |this, i| {
                set(this, values[i]);
                this.store_settings();
            },
            cx,
        )
        .into_any_element()
    }

    pub(super) fn set_taskmgr(&mut self, on: bool) {
        if self.demo {
            self.replaces_taskmgr = on;
            return;
        }
        #[cfg(windows)]
        {
            let done = if on {
                crate::taskmgr::replace()
            } else {
                crate::taskmgr::restore()
            };
            match done {
                Ok(()) => self.replaces_taskmgr = on,
                Err(e) => self.notice = Some(e),
            }
        }
    }

    fn open_windows_taskmgr(&mut self) {
        #[cfg(windows)]
        if !self.demo {
            if let Err(e) = crate::taskmgr::open_windows_one() {
                self.notice = Some(format!("Task Manager: {e}"));
            }
            return;
        }
        self.notice = Some("Would open the Windows Task Manager.".to_owned());
    }

    fn export_settings(&mut self) {
        let words = saved::backup_to_text(&self.settings, &self.saved);
        self.save_document("conn-settings.txt", &words);
    }

    fn import_settings(&mut self) {
        let Some(file) = super::processes::documents().map(|d| d.join("conn-settings.txt")) else {
            self.notice = Some("No Documents folder to read from.".to_owned());
            return;
        };
        if self.demo {
            self.notice = Some(format!("Would read {}", file.display()));
            return;
        }
        let found = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| saved::from_backup(&text, self.cores));
        let Some((settings, apps)) = found else {
            self.notice = Some(format!("No Conn settings file at {}", file.display()));
            return;
        };
        if settings.light != self.theme.light {
            self.switch_theme();
        }
        // A backup never switches the hang guard off without the warning.
        let guard_off = self.settings.guard_off;
        self.settings = settings;
        self.settings.guard_off = guard_off;
        self.saved = apps;
        // Imported values wait for the next start, or for Use.
        self.applied = self.saved.keys().cloned().collect();
        self.apply_units();
        #[cfg(windows)]
        {
            crate::tray::hotkey(self.settings.hotkey, &self.settings.hotkey_key);
            crate::sys::set_on_top(self.settings.on_top);
        }
        if saved::write(&saved::apps_file(), &saved::apps_to_text(&self.saved)).is_err() {
            self.notice = Some("The saved values could not be written.".to_owned());
            return;
        }
        self.notice = Some("Settings and saved values imported.".to_owned());
    }

    /// The PC's parts, in words. Serial numbers are not read.
    fn hardware_report(&self) -> String {
        let mut out = format!("Conn {}\r\n", env!("CARGO_PKG_VERSION"));
        for (name, words) in self.this_pc() {
            out += &format!("{name}: {words}\r\n");
        }
        out
    }

    /// The hardware list. No serial numbers, user names or addresses.
    pub(super) fn this_pc(&self) -> Vec<(String, String)> {
        use super::widgets::gigabytes;
        let (m, facts) = (&self.machine, &self.facts);
        let mut list = Vec::new();
        let mut add = |name: &str, words: String| {
            if !words.trim().is_empty() {
                list.push((name.to_owned(), words));
            }
        };
        add("System", conn_core::system_name());
        add("Motherboard", facts.board.0.clone());
        add("Firmware", facts.board.1.clone());
        add(
            "Processor",
            format!(
                "{} ({} cores, {} threads)",
                m.cpu_name,
                m.cores,
                m.threads.len()
            ),
        );
        add("Memory", gigabytes(m.ram_total));
        for slot in facts.slots.iter().filter(|s| s.size > 0) {
            let speed = match slot.speed {
                0 => String::new(),
                speed => format!(", {speed} MT/s"),
            };
            add(
                &format!("Slot {}", slot.name),
                format!(
                    "{}{speed} {} {}",
                    gigabytes(slot.size),
                    slot.maker,
                    slot.part
                ),
            );
        }
        add(
            "Graphics",
            self.gpu_name.clone().unwrap_or_else(|| "none named".into()),
        );
        for (mount, model, bus) in &facts.drives {
            let size = m
                .disks
                .iter()
                .find(|d| d.mount == *mount)
                .map_or_else(String::new, |d| {
                    format!(", {}, {} free", gigabytes(d.total), gigabytes(d.free))
                });
            add(&format!("Drive {mount}"), format!("{model} ({bus}){size}"));
        }
        for a in &m.adapters {
            add("Network adapter", a.name.clone());
        }
        list
    }

    /// Facts for a bug report. No file, app, user or network names.
    fn diagnostics(&self) -> String {
        format!(
            "Conn {}\nSystem: {}\nThreads: {}\nMemory: {}\nGraphics: {}\nAdministrator: {}\n\
             Installed: {}\nProcessor temperature: {}\nSample mode: {}",
            env!("CARGO_PKG_VERSION"),
            conn_core::system_name(),
            self.cores,
            super::widgets::gigabytes(self.reading.ram_total),
            self.gpu_name.as_deref().unwrap_or("none named"),
            self.elevated,
            self.installed,
            self.sensor.words(),
            self.demo
        )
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

    pub(super) fn set_at_sign_in(&mut self, on: bool) {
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
            let manager = std::path::Path::new(&self.settings.file_manager);
            if manager.is_file() {
                // It gets the folder itself, or the one that holds the file.
                let folder = if path.is_dir() {
                    path
                } else {
                    path.parent().unwrap_or(path)
                };
                if let Err(e) = std::process::Command::new(manager).arg(folder).spawn() {
                    self.notice = Some(format!("The file manager did not start: {e}"));
                }
            } else {
                crate::sys::show_in_explorer(path);
            }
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

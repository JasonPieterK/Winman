//! Each part of the PC: a live graph and the facts about it.

use super::widgets::Mirror as _;
use std::collections::VecDeque;
use std::rc::Rc;

use conn_core::Machine;
use gpui::{
    AnyElement, App, Bounds, Context, Div, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement, Pixels, SharedString, Styled, Window, canvas, div, prelude::*,
    px, relative,
};

use super::stack::stacked;
use super::theme::Theme;
use super::widgets::{
    Look, Press as _, area, button, card, gigabytes, icon, net_rate, rate, spaced, strong, swatch,
    text,
};
use super::{Conn, Dialog, Menu, Metric, Words};
use crate::worker::Command;

#[derive(Clone, PartialEq, Eq)]
pub enum Device {
    Cpu,
    Memory,
    Gpu,
    Npu,
    /// By mount point.
    Disk(String),
    /// By adapter name.
    Net(String),
}

const KEEP: usize = 60;

impl Device {
    /// How the settings name this part.
    pub fn key(&self) -> String {
        match self {
            Device::Cpu => "cpu".to_owned(),
            Device::Memory => "memory".to_owned(),
            Device::Gpu => "gpu".to_owned(),
            Device::Npu => "npu".to_owned(),
            Device::Disk(mount) => format!("disk:{mount}"),
            Device::Net(name) => format!("net:{name}"),
        }
    }
}

fn of_hundred(value: Option<u8>) -> String {
    value.map_or_else(|| "Not reported".to_owned(), |v| format!("{v}%"))
}

fn push(line: &mut VecDeque<f32>, value: f32) {
    line.push_back(value);
    while line.len() > KEEP {
        line.pop_front();
    }
}

impl Conn {
    /// Keep a minute of each disk, adapter and thread.
    pub(super) fn take_machine(&mut self, machine: Box<Machine>) {
        for disk in &machine.disks {
            let line = self.device_lines.entry(disk.mount.clone()).or_default();
            push(line, (disk.read + disk.write) as f32);
        }
        for adapter in &machine.adapters {
            let line = self.device_lines.entry(adapter.name.clone()).or_default();
            push(line, (adapter.down + adapter.up) as f32);
        }
        self.thread_lines
            .resize_with(machine.threads.len(), VecDeque::new);
        for (line, value) in self.thread_lines.iter_mut().zip(&machine.threads) {
            push(line, *value);
        }
        if let Some(npu) = self.reading.npu {
            push(&mut self.npu_line, npu);
        }
        for (kind, value) in &self.reading.engines {
            push(self.engine_lines.entry(kind.clone()).or_default(), *value);
        }
        self.machine = *machine;
    }

    fn device_name(&self, key: &str) -> Option<String> {
        self.settings
            .device_names
            .split('|')
            .filter_map(|e| e.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, name)| name.to_owned())
    }

    /// Give a part a name of the user's own, or drop it when empty.
    pub(super) fn name_device(&mut self, key: &str, name: &str) {
        let mut names: Vec<String> = self
            .settings
            .device_names
            .split('|')
            .filter(|e| !e.is_empty() && e.split_once('=').is_none_or(|(k, _)| k != key))
            .map(str::to_owned)
            .collect();
        let name = name.replace(['|', '\n', '\r'], " ");
        if !name.trim().is_empty() {
            names.push(format!("{key}={}", name.trim()));
        }
        self.settings.device_names = names.join("|");
    }

    /// Save what is known of this PC and of the part that is shown.
    fn device_tools(&self, device: &Device, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let small = |id: &'static str, glyph: &str, label: &'static str| {
            button(&t, id, glyph, label, Look::Quiet)
                .h(px(28.))
                .px(px(9.))
        };
        let mut row = div()
            .flex_rtl()
            .flex_wrap()
            .gap(px(6.))
            .child(
                small("copy-specs", "save", "Copy specs").on_press(cx.listener(
                    |this, _, _, cx| {
                        let all = this
                            .this_pc()
                            .iter()
                            .map(|(name, words)| format!("{name}: {words}"))
                            .collect::<Vec<_>>()
                            .join("\n");
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(all));
                        this.notice = Some("Copied. It has no serial numbers.".to_owned());
                        cx.notify();
                    },
                )),
            )
            .child(
                small("device-csv", "download", "Export CSV").on_press(cx.listener(
                    |this, _, _, cx| {
                        this.export_machine();
                        cx.notify();
                    },
                )),
            );
        if let Device::Net(name) = device
            && let Some(adapter) = self.machine.adapters.iter().find(|a| a.name == *name)
        {
            let words = adapter.addresses.join(", ");
            row = row.child(
                small("copy-address", "save", "Copy addresses").on_press(cx.listener(
                    move |this, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(words.clone()));
                        this.notice = Some("Copied.".to_owned());
                        cx.notify();
                    },
                )),
            );
        }
        row
    }

    /// The picked part's last minute, one line a second.
    fn export_machine(&mut self) {
        let line: Vec<f32> = match &self.device {
            Device::Cpu => self
                .trace(Metric::Cpu)
                .iter()
                .map(|p| p.1 * 100.0)
                .collect(),
            Device::Gpu => self
                .trace(Metric::Gpu)
                .iter()
                .map(|p| p.1 * 100.0)
                .collect(),
            Device::Memory => self
                .trace(Metric::Ram)
                .iter()
                .map(|p| p.1 * 100.0)
                .collect(),
            Device::Npu => self.npu_line.iter().copied().collect(),
            Device::Disk(key) | Device::Net(key) => self
                .device_lines
                .get(key)
                .map(|l| l.iter().copied().collect())
                .unwrap_or_default(),
        };
        let unit = match self.device {
            Device::Disk(_) | Device::Net(_) => "Bytes per second",
            _ => "Percent",
        };
        let mut out = format!("Sample,{unit}\r\n");
        for (i, value) in line.iter().enumerate() {
            out += &format!("{i},{value:.1}\r\n");
        }
        let part = super::processes::csv(&self.device.key());
        out += &format!("Part,{part}\r\n");
        self.save_document("conn-performance.csv", &out);
    }

    /// A device's last minute, as (age in seconds, 0..1 of its top).
    fn device_line(&self, device: &Device) -> Vec<(f32, f32)> {
        match device {
            Device::Cpu => self.trace(Metric::Cpu),
            Device::Gpu => self.trace(Metric::Gpu),
            Device::Npu => spaced(
                &self.npu_line.iter().map(|v| v / 100.0).collect::<Vec<_>>(),
                1.0,
                self.glide(),
            ),
            Device::Memory => self.trace(Metric::Ram),
            // One disk or adapter is read once a second.
            Device::Disk(key) | Device::Net(key) => {
                self.device_lines.get(key).map_or_else(Vec::new, |line| {
                    // Rates have no top, so the busiest second sets it.
                    let top = line.iter().copied().fold(1_000_000.0, f32::max);
                    let shares: Vec<f32> = line.iter().map(|v| v / top).collect();
                    spaced(&shares, 1.0, self.glide())
                })
            }
        }
    }

    /// The reading whose per app parts make up a device's line. Windows does
    /// not say which disk or adapter an app used, so with more than one of
    /// them the line stays in one colour.
    fn split_by_app(&self, device: &Device) -> Option<Metric> {
        match device {
            Device::Cpu => Some(Metric::Cpu),
            Device::Gpu => Some(Metric::Gpu),
            Device::Memory => Some(Metric::Ram),
            Device::Disk(_) => (self.machine.disks.len() == 1).then_some(Metric::Disk),
            Device::Net(_) => (self.machine.adapters.len() == 1).then_some(Metric::Net),
            Device::Npu => None,
        }
    }

    fn device_graph(&self, device: &Device, span: f32) -> AnyElement {
        let t = self.theme;
        match self.split_by_app(device) {
            Some(metric) => stacked(self.stacked(metric), span).into_any_element(),
            None => area(
                self.device_line(device),
                span,
                Theme::alpha(t.acc, 0.18),
                t.acc,
            )
            .into_any_element(),
        }
    }

    fn device_row(
        &self,
        device: Device,
        glyph: &'static str,
        name: String,
        value: String,
        keys: Rc<[String]>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let on = self.device == device;
        let tail = self.device_graph(&device, 24.0);
        let key = device.key();
        let menu = (self.menu == Some(Menu::Device(key.clone()))).then(|| {
            let rename = key.clone();
            let hide = key.clone();
            let rename: Box<dyn Fn(&mut Conn)> = Box::new(move |this| this.rename_device(&rename));
            let hide: Box<dyn Fn(&mut Conn)> = Box::new(move |this| this.hide_device(&hide));
            self.popup(vec![("Rename", false, rename), ("Hide", false, hide)], cx)
        });
        let (right, typed, dropped) = (key.clone(), key.clone(), key.clone());
        let (keyed, moved) = (keys.clone(), keys);
        let row = div()
            .id(SharedString::from(format!("device-{key}")))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.menu = Some(Menu::Device(right.clone()));
                    cx.notify();
                }),
            )
            .on_drag(Moved(key, name.clone()), |dragged, _, _, cx| {
                cx.new(|_| dragged.clone())
            })
            .on_drop(cx.listener(move |this, from: &Moved, _, cx| {
                this.move_device(&moved, &from.0, &dropped);
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let held = &event.keystroke.modifiers;
                let at = keyed.iter().position(|k| *k == typed).unwrap_or(0);
                // The neighbour that is shown: a hidden one is stepped over.
                let hidden = this.settings.hidden_devices.clone();
                let shown = |k: &&String| !hidden.split('|').any(|h| h == k.as_str());
                match event.keystroke.key.as_str() {
                    "up" if held.alt => {
                        if let Some(to) = keyed[..at].iter().rev().find(shown) {
                            this.move_device(&keyed, &typed, to);
                        }
                    }
                    "down" if held.alt => {
                        if let Some(to) = keyed.iter().skip(at + 1).find(shown) {
                            this.move_device(&keyed, &typed, to);
                        }
                    }
                    "f2" => this.rename_device(&typed),
                    "menu" | "apps" => this.menu = Some(Menu::Device(typed.clone())),
                    "f10" if held.shift => this.menu = Some(Menu::Device(typed.clone())),
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .flex_rtl()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(62.))
            .px(px(10.))
            .rounded(px(14.))
            .border_1()
            .border_color(if on {
                gpui::Hsla::from(t.acc)
            } else {
                gpui::transparent_black()
            })
            .when(on, |el| el.bg(t.well))
            .cursor_pointer()
            .hover(|s| s.bg(Theme::alpha(t.t1, 0.07)))
            .child(icon(glyph, 18., t.acct))
            .child(
                div()
                    .flex_rtl()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(strong(name, 13.5, t.t1).truncate())
                    .child(text(value, 12., t.t3).truncate()),
            )
            .child(div().w(px(74.)).h(px(34.)).flex_none().child(tail))
            .on_press(cx.listener(move |this, _, _, cx| {
                this.device = device.clone();
                cx.notify();
            }));
        div()
            .flex_none()
            .child(row)
            .children(menu)
            .into_any_element()
    }

    fn rename_device(&mut self, key: &str) {
        self.input = self.device_name(key).unwrap_or_default();
        self.dialog = Some(Dialog::Words(Words::DeviceName(key.to_owned())));
    }

    fn hide_device(&mut self, key: &str) {
        self.settings.hidden_devices =
            super::processes::toggled(&self.settings.hidden_devices, key, true).replace(',', "|");
        self.store_settings();
    }

    /// Put one part where another is.
    fn move_device(&mut self, keys: &[String], from: &str, to: &str) {
        self.settings.device_order = reordered(keys, from, to).join("|");
        self.store_settings();
    }

    /// The bar between the device list and the rest: drag it to change the
    /// list's width.
    fn width_handle(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let entity = cx.entity();
        let drag = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                let view = entity.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, _, _, cx| {
                    if e.button == MouseButton::Left && bounds.contains(&e.position) {
                        view.update(cx, |this, _| {
                            this.width_drag = Some((f32::from(e.position.x), width));
                        });
                    }
                });
                let view = entity.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, _, _, cx| {
                    view.update(cx, |this, cx| {
                        let Some((from, was)) = this.width_drag else {
                            return;
                        };
                        if e.pressed_button != Some(MouseButton::Left) {
                            this.width_drag = None;
                            this.store_settings();
                            return;
                        }
                        let mut moved = f32::from(e.position.x) - from;
                        // Mirrored, the list is on the other side.
                        if super::lang::right_to_left() {
                            moved = -moved;
                        }
                        this.settings.device_width = (was + moved).clamp(200.0, 460.0) as u32;
                        cx.notify();
                    });
                });
            },
        )
        .size_full();
        div()
            .w(px(9.))
            .flex_none()
            .h_full()
            .cursor_col_resize()
            .hover(|s| s.bg(Theme::alpha(t.t1, 0.08)))
            .child(drag)
    }

    /// What the memory is holding, as one bar.
    fn composition(&self, total: u64, modified: u64, standby: u64, free: u64) -> Div {
        let t = self.theme;
        let used = total.saturating_sub(modified + standby + free);
        let parts = [
            ("In use", used, t.acc),
            ("Modified", modified, t.bad),
            ("Standby", standby, t.t3),
            ("Free", free, t.well),
        ];
        let bar = parts.iter().fold(
            div()
                .flex_rtl()
                .h(px(18.))
                .rounded(px(6.))
                .border_1()
                .border_color(t.line)
                .overflow_hidden(),
            |bar, (_, bytes, color)| {
                let share = *bytes as f32 / total.max(1) as f32;
                bar.child(div().h_full().w(relative(share)).bg(*color))
            },
        );
        let keys = parts.iter().map(|(name, bytes, color)| {
            div()
                .flex_rtl()
                .items_center()
                .gap(px(6.))
                .child(div().size(px(10.)).rounded(px(3.)).bg(*color))
                .child(text(format!("{name} {}", gigabytes(*bytes)), 12., t.t2))
        });
        card(&t)
            .flex_none()
            .p(px(14.))
            .gap(px(8.))
            .child(bar)
            .child(div().flex_rtl().flex_wrap().gap(px(14.)).children(keys))
    }

    fn fact(&self, label: &'static str, value: String) -> Div {
        self.named_fact(label.to_owned(), value)
    }

    /// A fact whose label comes from the PC, such as a slot's name.
    fn named_fact(&self, label: String, value: String) -> Div {
        let t = self.theme;
        div()
            .flex_rtl()
            .flex_col()
            .w(px(188.))
            .py(px(6.))
            .child(text(label, 12., t.t3))
            .child(strong(value, 17., t.t1).truncate())
    }

    pub(super) fn performance(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let m = &self.machine;
        let r = &self.reading;
        let percent = |v: Option<f32>| v.map_or_else(|| "n/a".to_owned(), |v| format!("{v:.0}%"));
        let degrees = |c: Option<f32>| c.map_or_else(|| "n/a".to_owned(), |c| format!("{c:.0} °C"));
        let speed = |bytes: u64| {
            let (v, u) = rate(bytes);
            format!("{v} {u}")
        };
        let net_speed = |bytes: u64| {
            let (v, u) = net_rate(bytes);
            format!("{v} {u}")
        };

        let mut entries: Vec<(Device, &'static str, String, String)> = vec![
            (Device::Cpu, "cpu", "CPU".into(), format!("{:.0}%", r.cpu)),
            (
                Device::Memory,
                "ram",
                "Memory".into(),
                format!("{} of {}", gigabytes(r.ram), gigabytes(r.ram_total)),
            ),
            (
                Device::Gpu,
                "gpu",
                "GPU".into(),
                match r.gpu_temperature {
                    Some(c) => format!("{}, {c:.0} °C", percent(r.gpu)),
                    None => percent(r.gpu),
                },
            ),
        ];
        if self.npu_name.is_some() {
            entries.push((Device::Npu, "layers", "NPU".into(), percent(r.npu)));
        }
        entries.extend(m.disks.iter().map(|d| {
            (
                Device::Disk(d.mount.clone()),
                "disk",
                format!("Disk {}", d.mount),
                speed(d.read + d.write),
            )
        }));
        entries.extend(m.adapters.iter().map(|a| {
            (
                Device::Net(a.name.clone()),
                "net",
                a.name.clone(),
                net_speed(a.down + a.up),
            )
        }));
        // The user's names, order and hidden parts.
        for entry in &mut entries {
            if let Some(name) = self.device_name(&entry.0.key()) {
                entry.2 = name;
            }
        }
        let order: Vec<&str> = self.settings.device_order.split('|').collect();
        entries.sort_by_key(|e| {
            let key = e.0.key();
            order.iter().position(|k| *k == key).unwrap_or(order.len())
        });
        let all_keys: Rc<[String]> = entries.iter().map(|e| e.0.key()).collect();
        let hidden: Vec<&str> = self.settings.hidden_devices.split('|').collect();
        let before = entries.len();
        entries.retain(|e| !hidden.contains(&e.0.key().as_str()));
        let hidden_count = before - entries.len();

        let device = self.device.clone();
        let (title, sub, mut facts): (String, String, Vec<Div>) = match &device {
            Device::Cpu => (
                "CPU".into(),
                m.cpu_name.clone(),
                vec![
                    self.fact("In use", format!("{:.0}%", r.cpu)),
                    self.fact("Speed", format!("{:.2} GHz", m.mhz as f64 / 1000.0)),
                    self.fact("In Windows itself", percent(m.kernel)),
                    self.fact("Cores", m.cores.to_string()),
                    self.fact("Threads", m.threads.len().to_string()),
                    self.fact(
                        "Processes",
                        self.apps
                            .iter()
                            .map(|a| a.procs.len())
                            .sum::<usize>()
                            .to_string(),
                    ),
                    self.fact(
                        "Up time",
                        format!("{} h {} min", m.uptime / 3600, m.uptime / 60 % 60),
                    ),
                    self.fact(
                        "Temperature",
                        match (r.cpu_temperature, self.settings.cpu_sensor) {
                            (Some(c), _) => format!("{c:.0} °C"),
                            (None, false) => "Off, see Settings".to_owned(),
                            (None, true) => "n/a".to_owned(),
                        },
                    ),
                    self.fact("Board sensor", degrees(m.board_temperature)),
                ]
                .into_iter()
                .chain(
                    m.memory
                        .map(|k| self.fact("Handles", k.handles.to_string())),
                )
                .chain(
                    m.memory
                        .map(|k| self.fact("All threads", k.threads.to_string())),
                )
                .chain(m.battery.map(|b| {
                    let how = match (b.plugged_in, b.seconds_left) {
                        (true, _) => "plugged in".to_owned(),
                        (false, Some(s)) => format!("{} h {} min", s / 3600, s / 60 % 60),
                        (false, None) => "on battery".to_owned(),
                    };
                    self.fact("Battery", format!("{}%, {how}", b.percent))
                }))
                .collect(),
            ),
            Device::Memory => (
                "Memory".into(),
                format!("{} installed", gigabytes(m.ram_total)),
                vec![
                    self.fact("In use", gigabytes(m.ram_used)),
                    self.fact("Available", gigabytes(m.ram_free)),
                    self.fact("Page file in use", gigabytes(m.swap_used)),
                    self.fact("Page file size", gigabytes(m.swap_total)),
                ]
                .into_iter()
                .chain(m.memory.into_iter().flat_map(|k| {
                    [
                        self.fact(
                            "Committed",
                            format!(
                                "{} of {}",
                                gigabytes(k.commit_used),
                                gigabytes(k.commit_limit)
                            ),
                        ),
                        self.fact("Most committed", gigabytes(k.commit_peak)),
                        self.fact("Cached files", gigabytes(k.cached)),
                        self.fact("Paged pool", gigabytes(k.paged_pool)),
                        self.fact("Non-paged pool", gigabytes(k.nonpaged_pool)),
                    ]
                }))
                .collect(),
            ),
            Device::Gpu => (
                "GPU".into(),
                self.gpu_name
                    .clone()
                    .unwrap_or_else(|| "Windows names no graphics card".into()),
                vec![
                    self.fact("Busiest engine", percent(r.gpu)),
                    self.fact(
                        "Temperature",
                        degrees(r.gpu_temperature.or(m.gpu_temperature)),
                    ),
                    self.fact("Power, of the card's limit", percent(m.gpu_power)),
                    self.fact(
                        "Fan",
                        m.gpu_fan
                            .map_or_else(|| "n/a".to_owned(), |rpm| format!("{rpm} rpm")),
                    ),
                    self.fact(
                        "Memory in use",
                        r.vram.map_or_else(|| "n/a".into(), gigabytes),
                    ),
                    self.fact(
                        "Memory on card",
                        r.vram_total.map_or_else(|| "n/a".into(), gigabytes),
                    ),
                ],
            ),
            Device::Npu => (
                "NPU".into(),
                self.npu_name.clone().unwrap_or_default(),
                vec![self.fact("Busiest engine", percent(r.npu))],
            ),
            Device::Disk(mount) => match m.disks.iter().find(|d| d.mount == *mount) {
                Some(d) => (
                    format!("Disk {}", d.mount),
                    format!("{} {}", d.kind, d.name),
                    vec![
                        self.fact("Reading", speed(d.read)),
                        self.fact("Writing", speed(d.write)),
                        self.fact("Size", gigabytes(d.total)),
                        self.fact("Free", gigabytes(d.free)),
                        self.fact("Temperature", degrees(d.temperature.map(f32::from))),
                        self.fact("Busy", percent(d.active)),
                        self.fact(
                            "Response time",
                            d.response.map_or_else(
                                || "n/a".to_owned(),
                                |ms| super::widgets::regional(format!("{ms:.1} ms")),
                            ),
                        ),
                    ]
                    .into_iter()
                    .chain(d.health.into_iter().flat_map(|h| {
                        [
                            self.fact(
                                "Drive's own verdict",
                                if h.warning { "Warning" } else { "No warning" }.to_owned(),
                            ),
                            self.fact("Life used", of_hundred(h.used)),
                            self.fact("Spare left", of_hundred(h.spare)),
                            self.fact("Written in total", gigabytes(h.written_bytes)),
                            self.fact("Read in total", gigabytes(h.read_bytes)),
                            self.fact("Powered on", format!("{} h", h.power_on_hours)),
                            self.fact("Switched on", format!("{} times", h.power_cycles)),
                            self.fact("Power lost", format!("{} times", h.unsafe_shutdowns)),
                            self.fact("Media errors", h.media_errors.to_string()),
                        ]
                    }))
                    .collect(),
                ),
                None => ("Disk".into(), "Removed".into(), Vec::new()),
            },
            Device::Net(name) => match m.adapters.iter().find(|a| a.name == *name) {
                Some(a) => (
                    a.name.clone(),
                    a.addresses.join(", "),
                    vec![
                        self.fact("Receiving", net_speed(a.down)),
                        self.fact("Sending", net_speed(a.up)),
                        self.fact("Received", gigabytes(a.received)),
                        self.fact("Sent", gigabytes(a.sent)),
                        self.fact("MAC address", a.mac.clone()),
                    ],
                ),
                None => ("Network".into(), "Removed".into(), Vec::new()),
            },
        };
        let seldom = &self.facts;
        match &device {
            Device::Npu => {}
            Device::Cpu => {
                if let Some(watts) = m.power_watts {
                    facts.push(self.fact(
                        "Package power",
                        super::widgets::regional(format!("{watts:.1} W")),
                    ));
                }
                if let Some([c1, c2, c3]) = m.idle_states {
                    facts.push(self.fact(
                        "Idle in C1, C2, C3",
                        format!("{c1:.0}%, {c2:.0}%, {c3:.0}%"),
                    ));
                }
                let part = if m.cpu_name.contains("AMD") {
                    "Chiplet"
                } else {
                    "Core"
                };
                for (number, degrees) in m.core_temps.iter().enumerate() {
                    facts.push(self.named_fact(
                        format!("{part} {number} temperature"),
                        format!("{degrees:.0} °C"),
                    ));
                }
                if let Some(limits) = m.power_limits {
                    for (name, watts) in [
                        ("Long power limit", limits.long),
                        ("Short power limit", limits.short),
                        ("Design power", limits.design),
                    ] {
                        if let Some(watts) = watts {
                            facts.push(self.fact(name, format!("{watts:.0} W")));
                        }
                    }
                }
                facts.extend(seldom.cpu.iter().map(|(n, v)| self.fact(n, v.clone())));
                facts.extend(m.fans.iter().map(|(number, rpm)| {
                    self.named_fact(format!("Board fan {number}"), format!("{rpm} rpm"))
                }));
                if !m.fans.is_empty() {
                    facts.push(self.fact("Fan chip", m.fan_chip.clone()));
                }
            }
            Device::Memory => {
                let packed: u64 = self
                    .apps
                    .iter()
                    .filter(|a| a.name.eq_ignore_ascii_case("Memory Compression"))
                    .map(|a| a.ram)
                    .sum();
                if packed > 0 {
                    facts.push(self.fact("Compressed memory", gigabytes(packed)));
                }
                for slot in &seldom.slots {
                    let words = if slot.size == 0 {
                        "Empty".to_owned()
                    } else if slot.speed == 0 {
                        gigabytes(slot.size)
                    } else {
                        format!("{}, {} MT/s", gigabytes(slot.size), slot.speed)
                    };
                    let part = format!("{} {}", slot.maker, slot.part);
                    let label = match part.trim() {
                        "" => format!("Slot {}", slot.name),
                        part => format!("Slot {}: {part}", slot.name),
                    };
                    facts.push(self.named_fact(label, words));
                }
                for (channel, t) in &m.timings {
                    let name = format!("Channel {}, ", (b'A' + *channel as u8) as char);
                    let mut add = |what: &str, value: String| {
                        facts.push(self.named_fact(format!("{name}{what}"), value));
                    };
                    add("speed", format!("{} MT/s", t.speed));
                    add(
                        "CL-tRCD-tRP-tRAS",
                        format!("{}-{}-{}-{}", t.cl, t.rcd_read, t.rp, t.ras),
                    );
                    // The rest is shown only where the controller says it.
                    if t.command_rate > 0 {
                        let gear = if t.gear_down { ", gear down" } else { "" };
                        add("command rate", format!("{}T{gear}", t.command_rate));
                    }
                    if t.rfc > 0 {
                        add(
                            "tRC, tRFC, tREFI",
                            format!("{}, {}, {}", t.rc, t.rfc, t.refi),
                        );
                    } else if t.rc > 0 {
                        add("tRC", t.rc.to_string());
                    }
                    if t.faw > 0 {
                        add(
                            "tFAW, tRRD, tWR",
                            format!("{}, {}/{}, {}", t.faw, t.rrd_short, t.rrd_long, t.wr),
                        );
                        add(
                            "tCWL, tWTR, tRTP",
                            format!("{}, {}/{}, {}", t.cwl, t.wtr_short, t.wtr_long, t.rtp),
                        );
                    } else if t.cwl > 0 {
                        add("tCWL", t.cwl.to_string());
                    }
                }
                for (slot, degrees) in &m.dimm_temps {
                    facts.push(self.named_fact(
                        format!("Module {} temperature", slot + 1),
                        format!("{degrees:.0} °C"),
                    ));
                }
                for (path, used, total) in &seldom.page_files {
                    let words = format!("{} of {}", gigabytes(*used), gigabytes(*total));
                    facts.push(self.named_fact(path.clone(), words));
                }
            }
            Device::Gpu => {
                facts.extend(seldom.gpu.iter().map(|(n, v)| self.fact(n, v.clone())));
            }
            Device::Disk(mount) => {
                if let Some((_, model, bus)) = seldom.drives.iter().find(|d| d.0 == *mount) {
                    facts.push(self.fact("Model", model.clone()));
                    facts.push(self.fact("Connected by", (*bus).to_owned()));
                }
            }
            Device::Net(name) => {
                if let Some((_, bits)) = seldom.links.iter().find(|l| l.0 == *name) {
                    let words = if *bits >= 1_000_000_000 {
                        super::widgets::regional(format!("{:.1} Gbps", *bits as f64 / 1e9))
                    } else {
                        format!("{} Mbps", bits / 1_000_000)
                    };
                    facts.push(self.fact("Link speed", words));
                }
            }
        }

        let width = match self.settings.device_width {
            0 => 272.,
            width => width.clamp(200, 460) as f32,
        };
        let list = card(&t)
            .id("devices")
            .w(px(width))
            .flex_none()
            .h_full()
            .p(px(8.))
            .gap(px(4.))
            .overflow_y_scroll()
            .children(entries.into_iter().map(|(d, glyph, name, value)| {
                self.device_row(d, glyph, name, value, all_keys.clone(), cx)
            }))
            .when(hidden_count > 0, |el| {
                el.child(
                    button(&t, "show-devices", "layers", "Show hidden", Look::Quiet)
                        .h(px(32.))
                        .flex_none()
                        .on_press(cx.listener(|this, _, _, cx| {
                            this.settings.hidden_devices.clear();
                            this.store_settings();
                            cx.notify();
                        })),
                )
            });

        let mut graph = card(&t)
            .flex_1()
            .min_h(px(280.))
            .p(px(20.))
            .gap(px(12.))
            .child(
                div()
                    .flex_rtl()
                    .items_baseline()
                    .gap(px(12.))
                    .child(strong(title, 22., t.t1))
                    .child(text(sub, 13., t.t3).flex_1().min_w_0().truncate())
                    .child(text("last 60 seconds", 12., t.t3)),
            )
            .child(self.device_tools(&device, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.device_graph(&device, 60.0)),
            );
        // Which colour is which app.
        if let Some(metric) = self.split_by_app(&device) {
            let apps = self.stacked(metric).apps;
            graph = graph.child(
                div()
                    .id("device-legend")
                    .flex_rtl()
                    .flex_wrap()
                    .flex_none()
                    .max_h(px(38.))
                    .overflow_y_scroll()
                    .gap_x(px(12.))
                    .gap_y(px(2.))
                    .children(apps.iter().map(|a| swatch(&t, a.clone(), t.app(a))))
                    .child(swatch(&t, "Other apps", t.c3)),
            );
        }

        if !m.skipped.is_empty() {
            let words = m.skipped.join(", ");
            facts.push(self.named_fact("Not read after a crash".to_owned(), words));
        }
        let retry = (!m.skipped.is_empty()).then(|| {
            button(&t, "retry-probes", "undo", "Read them again", Look::Quiet)
                .h(px(30.))
                .on_press(cx.listener(|this, _, _, cx| {
                    this.send(Command::RetryProbes);
                    cx.notify();
                }))
        });

        let mut right = div()
            .id("part")
            .overflow_y_scroll()
            .flex_rtl()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(12.))
            .child(graph);
        if device == Device::Memory
            && let Some((modified, standby, free)) = m.lists
        {
            right = right.child(self.composition(m.ram_total, modified, standby, free));
        }
        if device == Device::Gpu && !self.engine_lines.is_empty() {
            let together = self.settings.engines_together;
            let colors = [t.acc, t.ok, t.bad, t.t1, t.t3, gpui::rgb(0x6f_a8ff)];
            let engines = self.engine_lines.iter().map(|(kind, line)| {
                let now = line.back().copied().unwrap_or(0.0);
                let shares: Vec<f32> = line.iter().map(|v| v / 100.0).collect();
                div()
                    .flex_rtl()
                    .flex_col()
                    .w(px(188.))
                    .p(px(8.))
                    .gap(px(4.))
                    .rounded(px(12.))
                    .bg(t.well)
                    .child(
                        div()
                            .flex_rtl()
                            .justify_between()
                            .child(text(kind.clone(), 11.5, t.t3))
                            .child(strong(format!("{now:.0}%"), 11.5, t.t1)),
                    )
                    .child(div().h(px(32.)).child(area(
                        spaced(&shares, 1.0, self.glide()),
                        60.0,
                        Theme::alpha(t.acc, 0.18),
                        t.acc,
                    )))
            });
            let layout = self.segments(
                "engine-layout",
                &["One each", "One graph"],
                usize::from(together),
                92.,
                true,
                |this, i| {
                    this.settings.engines_together = i == 1;
                    this.store_settings();
                },
                cx,
            );
            let body = if together {
                let mut keys = div().flex_rtl().flex_wrap().gap(px(12.));
                let mut layers = div().relative().h(px(90.));
                for (i, (kind, line)) in self.engine_lines.iter().enumerate() {
                    let color = colors[i % colors.len()];
                    let now = line.back().copied().unwrap_or(0.0);
                    let shares: Vec<f32> = line.iter().map(|v| v / 100.0).collect();
                    keys = keys.child(
                        div()
                            .flex_rtl()
                            .items_center()
                            .gap(px(5.))
                            .child(div().size(px(9.)).rounded(px(5.)).bg(color))
                            .child(text(format!("{kind} {now:.0}%"), 11.5, t.t2)),
                    );
                    layers =
                        layers.child(div().absolute().top_0().left_0().size_full().child(area(
                            spaced(&shares, 1.0, self.glide()),
                            60.0,
                            gpui::Rgba { a: 0.0, ..color },
                            color,
                        )));
                }
                div()
                    .flex_rtl()
                    .flex_col()
                    .gap(px(8.))
                    .child(keys)
                    .child(layers)
            } else {
                div().flex_rtl().flex_wrap().gap(px(8.)).children(engines)
            };
            right = right.child(
                card(&t)
                    .id("engines")
                    .flex_none()
                    .max_h(px(200.))
                    .p(px(12.))
                    .gap(px(8.))
                    .overflow_y_scroll()
                    .child(div().flex_rtl().flex_none().child(layout))
                    .child(body),
            );
        }
        if device == Device::Cpu && !self.thread_lines.is_empty() {
            let mixed = !self.machine.efficient.is_empty();
            let kind = if mixed { self.core_kind } else { 0 };
            let threads = self.thread_lines.iter().enumerate().filter(|(i, _)| {
                let efficient = self.machine.efficient.get(*i) == Some(&true);
                kind == 0 || (kind == 2) == efficient
            });
            let threads = threads.map(|(i, line)| {
                let now = line.back().copied().unwrap_or(0.0);
                let tail: Vec<f32> = line
                    .iter()
                    .skip(line.len().saturating_sub(20))
                    .map(|v| v / 100.0)
                    .collect();
                div()
                    .flex_rtl()
                    .flex_col()
                    .w(px(124.))
                    .p(px(8.))
                    .gap(px(4.))
                    .rounded(px(12.))
                    .bg(t.well)
                    .child(
                        div()
                            .flex_rtl()
                            .justify_between()
                            .child(text(
                                match self.machine.efficient.get(i) {
                                    Some(true) => format!("Thread {i}, E"),
                                    Some(false) => format!("Thread {i}, P"),
                                    None => format!("Thread {i}"),
                                },
                                11.5,
                                t.t3,
                            ))
                            .child(strong(format!("{now:.0}%"), 11.5, t.t1)),
                    )
                    .child(div().h(px(26.)).child(area(
                        spaced(&tail, 1.0, self.glide()),
                        19.0,
                        Theme::alpha(t.acc, 0.18),
                        t.acc,
                    )))
            });
            right = right.child(
                card(&t)
                    .id("threads")
                    .flex_none()
                    .max_h(px(210.))
                    .p(px(12.))
                    .overflow_y_scroll()
                    .when(mixed, |el| {
                        el.child(self.segments(
                            "core-kind",
                            &["All", "Performance", "Efficiency"],
                            kind,
                            96.,
                            true,
                            |this, i| this.core_kind = i,
                            cx,
                        ))
                    })
                    .child(div().flex_rtl().flex_wrap().gap(px(8.)).children(threads)),
            );
        }
        right = right.child(
            card(&t)
                .flex_none()
                .px(px(20.))
                .py(px(10.))
                .child(div().flex_rtl().flex_wrap().gap_x(px(16.)).children(facts))
                .children(retry),
        );

        div()
            .flex_rtl()
            .size_full()
            .gap(px(3.))
            .child(list)
            .child(self.width_handle(width, cx))
            .child(right)
            .into_any_element()
    }
}

/// A part being dragged to another place in the list.
#[derive(Clone)]
struct Moved(String, String);

impl gpui::Render for Moved {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.1.clone())
    }
}

/// The keys with `from` put where `to` is.
fn reordered(keys: &[String], from: &str, to: &str) -> Vec<String> {
    let mut keys = keys.to_vec();
    let find = |keys: &[String], k: &str| keys.iter().position(|x| x == k);
    if let (Some(a), Some(b)) = (find(&keys, from), find(&keys, to)) {
        let moved = keys.remove(a);
        keys.insert(b, moved);
    }
    keys
}

#[cfg(test)]
mod reorder_tests {
    #[test]
    fn a_part_takes_the_place_it_is_dropped_on() {
        let keys: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        assert_eq!(super::reordered(&keys, "a", "c"), ["b", "c", "a"]);
        assert_eq!(super::reordered(&keys, "c", "a"), ["c", "a", "b"]);
        assert_eq!(super::reordered(&keys, "x", "a"), keys);
    }
}

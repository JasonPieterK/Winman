//! Each part of the PC: a live graph and the facts about it.

use std::collections::VecDeque;

use conn_core::Machine;
use gpui::{AnyElement, Context, Div, IntoElement, ParentElement, Styled, div, prelude::*, px};

use super::theme::Theme;
use super::widgets::{card, gigabytes, icon, rate, spark, strong, text};
use super::{Conn, Metric};

#[derive(Clone, PartialEq, Eq)]
pub enum Device {
    Cpu,
    Memory,
    Gpu,
    /// By mount point.
    Disk(String),
    /// By adapter name.
    Net(String),
}

const KEEP: usize = 60;

fn push(line: &mut VecDeque<f32>, value: f32) {
    line.push_back(value);
    while line.len() > KEEP {
        line.pop_front();
    }
}

impl Conn {
    /// Keep a minute of each disk, adapter and thread.
    pub(super) fn take_machine(&mut self, machine: Machine) {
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
        self.machine = machine;
    }

    /// A device's last minute, 0..1.
    fn device_line(&self, device: &Device) -> Vec<f32> {
        let metric = |m: Metric, top: f64| -> Vec<f32> {
            self.history
                .iter()
                .map(|p| (p.total[m as usize] / top.max(1.0)) as f32)
                .collect()
        };
        match device {
            Device::Cpu => metric(Metric::Cpu, 100.0),
            Device::Gpu => metric(Metric::Gpu, 100.0),
            Device::Memory => metric(Metric::Ram, self.reading.ram_total as f64),
            Device::Disk(key) | Device::Net(key) => {
                self.device_lines.get(key).map_or_else(Vec::new, |line| {
                    // Rates have no top, so the busiest second sets it.
                    let top = line.iter().copied().fold(1_000_000.0, f32::max);
                    line.iter().map(|v| v / top).collect()
                })
            }
        }
    }

    fn device_row(
        &self,
        i: usize,
        device: Device,
        glyph: &'static str,
        name: String,
        value: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let on = self.device == device;
        let line = self.device_line(&device);
        let tail = line[line.len().saturating_sub(24)..].to_vec();
        div()
            .id(("device", i))
            .flex()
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
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(strong(name, 13.5, t.t1).truncate())
                    .child(text(value, 12., t.t3).truncate()),
            )
            .child(
                div()
                    .w(px(74.))
                    .h(px(34.))
                    .flex_none()
                    .child(spark(tail, t.c3, t.acc, 4)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.device = device.clone();
                cx.notify();
            }))
            .into_any_element()
    }

    fn fact(&self, label: &'static str, value: String) -> Div {
        let t = self.theme;
        div()
            .flex()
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
                speed(a.down + a.up),
            )
        }));

        let device = self.device.clone();
        let (title, sub, facts): (String, String, Vec<Div>) = match &device {
            Device::Cpu => (
                "CPU".into(),
                m.cpu_name.clone(),
                vec![
                    self.fact("In use", format!("{:.0}%", r.cpu)),
                    self.fact("Speed", format!("{:.2} GHz", m.mhz as f64 / 1000.0)),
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
                ],
            ),
            Device::Memory => (
                "Memory".into(),
                format!("{} installed", gigabytes(m.ram_total)),
                vec![
                    self.fact("In use", gigabytes(m.ram_used)),
                    self.fact("Available", gigabytes(m.ram_free)),
                    self.fact("Page file in use", gigabytes(m.swap_used)),
                    self.fact("Page file size", gigabytes(m.swap_total)),
                ],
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
                    ],
                ),
                None => ("Disk".into(), "Removed".into(), Vec::new()),
            },
            Device::Net(name) => match m.adapters.iter().find(|a| a.name == *name) {
                Some(a) => (
                    a.name.clone(),
                    a.addresses.join(", "),
                    vec![
                        self.fact("Receiving", speed(a.down)),
                        self.fact("Sending", speed(a.up)),
                        self.fact("Received", gigabytes(a.received)),
                        self.fact("Sent", gigabytes(a.sent)),
                        self.fact("MAC address", a.mac.clone()),
                    ],
                ),
                None => ("Network".into(), "Removed".into(), Vec::new()),
            },
        };

        let list = card(&t)
            .id("devices")
            .w(px(272.))
            .flex_none()
            .h_full()
            .p(px(8.))
            .gap(px(4.))
            .overflow_y_scroll()
            .children(
                entries
                    .into_iter()
                    .enumerate()
                    .map(|(i, (d, glyph, name, value))| {
                        self.device_row(i, d, glyph, name, value, cx)
                    }),
            );

        let graph = card(&t)
            .flex_1()
            .min_h(px(200.))
            .p(px(20.))
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(12.))
                    .child(strong(title, 22., t.t1))
                    .child(text(sub, 13., t.t3).flex_1().min_w_0().truncate())
                    .child(text("last 60 seconds", 12., t.t3)),
            )
            .child(div().flex_1().min_h_0().child(spark(
                self.device_line(&device),
                t.c3,
                t.acc,
                6,
            )));

        let mut right = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(12.))
            .child(graph);
        if device == Device::Cpu && !self.thread_lines.is_empty() {
            let threads = self.thread_lines.iter().enumerate().map(|(i, line)| {
                let now = line.back().copied().unwrap_or(0.0);
                let tail: Vec<f32> = line
                    .iter()
                    .skip(line.len().saturating_sub(20))
                    .map(|v| v / 100.0)
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .w(px(124.))
                    .p(px(8.))
                    .gap(px(4.))
                    .rounded(px(12.))
                    .bg(t.well)
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(text(format!("Thread {i}"), 11.5, t.t3))
                            .child(strong(format!("{now:.0}%"), 11.5, t.t1)),
                    )
                    .child(div().h(px(26.)).child(spark(tail, t.c3, t.acc, 3)))
            });
            right = right.child(
                card(&t)
                    .id("threads")
                    .flex_none()
                    .max_h(px(210.))
                    .p(px(12.))
                    .overflow_y_scroll()
                    .child(div().flex().flex_wrap().gap(px(8.)).children(threads)),
            );
        }
        right = right.child(
            card(&t)
                .flex_none()
                .px(px(20.))
                .py(px(10.))
                .child(div().flex().flex_wrap().gap_x(px(16.)).children(facts)),
        );

        div()
            .flex()
            .size_full()
            .gap(px(12.))
            .child(list)
            .child(right)
            .into_any_element()
    }
}

//! Every running app and process: three views, the columns you choose, a
//! details pane and the tools that go with a process.

use super::widgets::Mirror as _;
use std::cmp::Ordering;
use std::collections::HashMap;

use conn_core::procs::{self, Fields, Info, Node, WindowAction};
use conn_core::{App as PcApp, Kind};
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, Div, ExternalPaths, IntoElement, ParentElement,
    Styled, div, prelude::*, px, relative, uniform_list,
};

use super::theme::Theme;
use super::widgets::{
    Look, Press as _, area, button, card, gigabytes, icon, rate, spaced, strong, text,
};
use super::{Conn, Dialog, Page, Words};
use crate::worker::{Command, Tool};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Apps,
    Tree,
    List,
    Users,
    Map,
}

impl View {
    const ALL: [View; 5] = [View::Apps, View::Tree, View::List, View::Users, View::Map];

    pub fn name(self) -> &'static str {
        match self {
            View::Apps => "Apps",
            View::Tree => "Tree",
            View::List => "List",
            View::Users => "Users",
            View::Map => "Map",
        }
    }

    pub fn from_name(name: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|v| v.name() == name)
            .unwrap_or_default()
    }
}

/// The narrowest and widest a column can be set.
const WIDTHS: (f32, f32) = (56.0, 560.0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Arrange {
    Earlier,
    Later,
    Narrower,
    Wider,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Col {
    Name,
    Count,
    Pid,
    User,
    Cpu,
    CpuTime,
    Gpu,
    Memory,
    Private,
    Disk,
    Threads,
    Handles,
    Priority,
    Arch,
    Admin,
    Session,
    Started,
    Title,
    Description,
    Company,
    Version,
    Path,
    Command,
    Controls,
    KernelTime,
    Peak,
    PageFaults,
    ReadTotal,
    WrittenTotal,
    Status,
    Npu,
    Parent,
    Signature,
    RunTime,
    Children,
    Windows,
    Suspended,
    Efficiency,
    Cores,
    IoPriority,
    MemoryPriority,
    UserTime,
    Switches,
    Virtual,
    Commit,
    Shared,
    PagedPool,
    NonPagedPool,
    HardFaults,
    Reads,
    Writes,
    OtherIo,
    OtherBytes,
    PeakThreads,
    GpuMemory,
    GpuEngine,
    NpuEngine,
    ReadRate,
    WriteRate,
    Receiving,
    Sending,
    Loopback,
    Power,
    PowerTrend,
}

/// Every column after the name, in the order they are shown.
const COLUMNS: [(Col, &str, f32); 63] = [
    (Col::Count, "Processes", 84.),
    (Col::Pid, "PID", 70.),
    (Col::User, "User", 110.),
    (Col::Cpu, "CPU", 78.),
    (Col::CpuTime, "CPU time", 90.),
    (Col::Gpu, "GPU", 70.),
    (Col::Npu, "NPU", 70.),
    (Col::Memory, "Memory", 92.),
    (Col::Private, "Private", 92.),
    (Col::Disk, "Disk", 92.),
    (Col::Threads, "Threads", 76.),
    (Col::Handles, "Handles", 80.),
    (Col::Priority, "Priority", 108.),
    (Col::Arch, "Type", 62.),
    (Col::Admin, "Admin", 66.),
    (Col::Session, "Session", 70.),
    (Col::Started, "Started", 90.),
    (Col::Title, "Window", 190.),
    (Col::Description, "Description", 190.),
    (Col::Company, "Company", 160.),
    (Col::Version, "Version", 120.),
    (Col::Path, "Path", 320.),
    (Col::Command, "Command line", 320.),
    (Col::KernelTime, "Kernel time", 98.),
    (Col::Peak, "Peak memory", 108.),
    (Col::PageFaults, "Page faults", 100.),
    (Col::ReadTotal, "Read total", 96.),
    (Col::WrittenTotal, "Written total", 108.),
    (Col::Status, "Status", 120.),
    (Col::Parent, "Parent", 150.0),
    (Col::Signature, "Signature", 120.0),
    (Col::RunTime, "Run time", 96.0),
    (Col::Children, "Children", 84.0),
    (Col::Windows, "Windows", 84.0),
    (Col::Suspended, "Suspended", 96.0),
    (Col::Efficiency, "Efficiency", 96.0),
    (Col::Cores, "Cores", 70.0),
    (Col::IoPriority, "I/O priority", 108.0),
    (Col::MemoryPriority, "Memory priority", 132.0),
    (Col::UserTime, "User time", 96.0),
    (Col::Switches, "Switches per s", 116.0),
    (Col::Virtual, "Virtual", 92.0),
    (Col::Commit, "Commit", 92.0),
    (Col::Shared, "Shared", 92.0),
    (Col::PagedPool, "Paged pool", 100.0),
    (Col::NonPagedPool, "Non-paged pool", 128.0),
    (Col::HardFaults, "Hard faults", 100.0),
    (Col::Reads, "Reads", 92.0),
    (Col::Writes, "Writes", 92.0),
    (Col::OtherIo, "Other I/O", 96.0),
    (Col::OtherBytes, "Other bytes", 108.0),
    (Col::PeakThreads, "Peak threads", 108.0),
    (Col::GpuMemory, "GPU memory", 108.0),
    (Col::GpuEngine, "GPU engine", 100.0),
    (Col::NpuEngine, "NPU engine", 100.0),
    (Col::ReadRate, "Read speed", 100.0),
    (Col::WriteRate, "Write speed", 100.0),
    (Col::Receiving, "Receiving", 100.0),
    (Col::Sending, "Sending", 100.0),
    (Col::Loopback, "Loopback", 100.0),
    (Col::Power, "Power", 90.0),
    (Col::PowerTrend, "Power trend", 110.0),
    (Col::Controls, "Controls", 170.),
];

pub const DEFAULT_COLUMNS: &str = "Processes,CPU,GPU,Memory,Disk,Controls";

/// The marks that can be switched off.
const MARKS: [&str; 8] = [
    "Not responding",
    "Unsigned",
    "Bad signature",
    "Growing",
    "Efficiency",
    "Suspended",
    "Admin",
    "32-bit",
];

/// A comma separated list with `item` put in or taken out.
pub(super) fn toggled(list: &str, item: &str, add: bool) -> String {
    let mut items: Vec<&str> = list
        .split(',')
        .filter(|i| !i.is_empty() && *i != item)
        .collect();
    if add {
        items.push(item);
    }
    items.join(",")
}

/// A small switch that says what it is.
fn chip(
    t: &Theme,
    id: (&'static str, usize),
    label: &'static str,
    on: bool,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex_rtl()
        .items_center()
        .gap(px(6.))
        .h(px(28.))
        .px(px(10.))
        .rounded(px(14.))
        .border_1()
        .border_color(if on { t.acc } else { t.line })
        .cursor_pointer()
        .when(on, |el| el.child(icon("check", 12., t.acct)))
        .child(text(label, 12.5, if on { t.t1 } else { t.t3 }))
}

/// The rows' height and the narrowest the name may get.
const ROW: f32 = 40.0;
const NAME: f32 = 230.0;

#[derive(Clone, PartialEq, Eq)]
pub struct Picked {
    pub key: String,
    /// `None` is the whole app.
    pub pid: Option<u32>,
}

#[derive(Clone)]
struct Row {
    /// A heading over a group of apps, with no process behind it.
    section: bool,
    key: String,
    name: String,
    pid: Option<u32>,
    count: usize,
    kind: Kind,
    cpu: f32,
    gpu: Option<f32>,
    ram: u64,
    disk: u64,
    depth: u16,
    /// Whether it can be opened, and is.
    open: Option<bool>,
    info: Info,
    /// The parent's name and how many processes it started.
    parent: String,
    children: usize,
    /// Bytes a second: received, sent, and within this PC.
    net: Option<(u64, u64, u64)>,
    /// Its use over the last half minute, percent of the PC.
    trend: f32,
    /// When memory is shown as a share: the PC's memory, else 0.
    of: u64,
    /// A window's title, for the row of one window.
    window: Option<String>,
}

/// How hard something works the PC, in words.
fn power(load: f32) -> &'static str {
    match load {
        l if l < 1.0 => "Very low",
        l if l < 10.0 => "Low",
        l if l < 30.0 => "Moderate",
        l if l < 60.0 => "High",
        _ => "Very high",
    }
}

fn ago(started: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let seconds = now.saturating_sub(started);
    match seconds {
        _ if started == 0 => String::new(),
        0..60 => format!("{seconds} s ago"),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86400 => format!("{} h ago", seconds / 3600),
        _ => format!("{} d ago", seconds / 86400),
    }
}

fn duration(milliseconds: u64) -> String {
    let s = milliseconds / 1000;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// Small amounts, such as a process's share of Windows' own memory.
fn kilobytes(bytes: u64) -> String {
    if bytes == 0 {
        String::new()
    } else if bytes < 1 << 20 {
        format!("{} KB", bytes >> 10)
    } else {
        gigabytes(bytes)
    }
}

fn number(value: u64) -> String {
    if value == 0 {
        String::new()
    } else {
        value.to_string()
    }
}

fn value(row: &Row, column: Col) -> String {
    let info = &row.info;
    let speed = |bytes: u64| {
        let (v, u) = rate(bytes);
        format!("{v} {u}")
    };
    match column {
        Col::Name => row.name.clone(),
        Col::Count => number(row.count as u64),
        Col::Pid => row.pid.map_or_else(String::new, |p| p.to_string()),
        Col::User => info.user.clone(),
        Col::Cpu => super::widgets::regional(format!("{:.1}%", row.cpu)),
        Col::CpuTime => duration(info.cpu_time),
        Col::Gpu => row.gpu.map_or_else(
            || "n/a".into(),
            |g| super::widgets::regional(format!("{g:.1}%")),
        ),
        Col::Memory if row.of > 0 => {
            super::widgets::regional(format!("{:.1}%", row.ram as f64 * 100.0 / row.of as f64))
        }
        Col::Private if row.of > 0 => super::widgets::regional(format!(
            "{:.1}%",
            info.private as f64 * 100.0 / row.of as f64
        )),
        Col::Memory => gigabytes(row.ram),
        Col::Private => gigabytes(info.private),
        Col::Disk => speed(row.disk),
        Col::Threads => number(u64::from(info.threads)),
        Col::Handles => number(u64::from(info.handles)),
        Col::Priority => info.priority.to_owned(),
        Col::Arch => info.arch.to_owned(),
        Col::Admin => match info.elevated {
            Some(true) => "Yes".into(),
            Some(false) => "No".into(),
            None => String::new(),
        },
        Col::Session => info.session.to_string(),
        Col::Started => ago(info.started),
        Col::Title => info.title.clone(),
        Col::Description => info.description.clone(),
        Col::Company => info.company.clone(),
        Col::Version => info.version.clone(),
        Col::Path => info.path.clone(),
        Col::Command => info.command.clone(),
        Col::Controls => String::new(),
        Col::KernelTime => duration(info.kernel_time),
        Col::Peak => gigabytes(info.peak),
        Col::PageFaults => number(u64::from(info.page_faults)),
        Col::ReadTotal => gigabytes(info.read),
        Col::WrittenTotal => gigabytes(info.written),
        Col::Npu => info.npu.map_or_else(
            || "n/a".into(),
            |n| super::widgets::regional(format!("{n:.1}%")),
        ),
        Col::Status if info.hung => "Not responding".into(),
        Col::Status => String::new(),
        Col::Parent => row.parent.clone(),
        Col::Signature => info.signed.to_owned(),
        Col::RunTime if info.started > 0 => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            duration(now.saturating_sub(info.started) * 1000)
        }
        Col::RunTime => String::new(),
        Col::Children => number(row.children as u64),
        Col::Windows => number(info.windows.len() as u64),
        Col::Suspended if info.counters.suspended => "Yes".into(),
        Col::Suspended => String::new(),
        Col::Efficiency if info.efficiency => "On".into(),
        Col::Efficiency => String::new(),
        Col::Cores => number(u64::from(info.cores)),
        Col::IoPriority => info.io_priority.to_owned(),
        Col::MemoryPriority => info.memory_priority.to_owned(),
        Col::UserTime => duration(info.counters.user_time),
        Col::Switches => number(info.switch_rate),
        Col::Virtual => gigabytes(info.counters.virtual_size),
        Col::Commit => gigabytes(info.counters.commit),
        Col::Shared => gigabytes(info.counters.shared),
        Col::PagedPool => kilobytes(info.counters.paged_pool),
        Col::NonPagedPool => kilobytes(info.counters.nonpaged_pool),
        Col::HardFaults => number(u64::from(info.counters.hard_faults)),
        Col::Reads => number(info.counters.read_ops),
        Col::Writes => number(info.counters.write_ops),
        Col::OtherIo => number(info.counters.other_ops),
        Col::OtherBytes => gigabytes(info.counters.other_bytes),
        Col::PeakThreads => number(u64::from(info.counters.peak_threads)),
        Col::GpuMemory => info.gpu_memory.map_or_else(|| "n/a".into(), gigabytes),
        Col::GpuEngine => info.gpu_engine.clone(),
        Col::NpuEngine => info.npu_engine.clone(),
        Col::ReadRate => speed(info.read_rate),
        Col::WriteRate => speed(info.write_rate),
        Col::Receiving => row.net.map_or_else(String::new, |n| speed(n.0)),
        Col::Sending => row.net.map_or_else(String::new, |n| speed(n.1)),
        Col::Loopback => row.net.map_or_else(String::new, |n| speed(n.2)),
        Col::Power => power(row.cpu + row.gpu.unwrap_or(0.0)).to_owned(),
        Col::PowerTrend => power(row.trend).to_owned(),
    }
}

/// The number a column sorts by, where it holds one.
fn amount(row: &Row, column: Col) -> Option<f64> {
    let c = &row.info.counters;
    let exact = |v: u64| Some(v as f64);
    match column {
        Col::RunTime => Some(-(row.info.started as f64)),
        Col::Children => exact(row.children as u64),
        Col::Windows => exact(row.info.windows.len() as u64),
        Col::Cores => exact(u64::from(row.info.cores)),
        Col::UserTime => exact(c.user_time),
        Col::Switches => exact(row.info.switch_rate),
        Col::Virtual => exact(c.virtual_size),
        Col::Commit => exact(c.commit),
        Col::Shared => exact(c.shared),
        Col::PagedPool => exact(c.paged_pool),
        Col::NonPagedPool => exact(c.nonpaged_pool),
        Col::HardFaults => exact(u64::from(c.hard_faults)),
        Col::Reads => exact(c.read_ops),
        Col::Writes => exact(c.write_ops),
        Col::OtherIo => exact(c.other_ops),
        Col::OtherBytes => exact(c.other_bytes),
        Col::PeakThreads => exact(u64::from(c.peak_threads)),
        Col::GpuMemory => exact(row.info.gpu_memory.unwrap_or(0)),
        Col::ReadRate => exact(row.info.read_rate),
        Col::WriteRate => exact(row.info.write_rate),
        Col::Receiving => exact(row.net.map_or(0, |n| n.0)),
        Col::Sending => exact(row.net.map_or(0, |n| n.1)),
        Col::Loopback => exact(row.net.map_or(0, |n| n.2)),
        Col::Power => Some(f64::from(row.cpu + row.gpu.unwrap_or(0.0))),
        Col::PowerTrend => Some(f64::from(row.trend)),
        _ => None,
    }
}

/// Largest first for amounts, A to Z for words.
fn order(a: &Row, b: &Row, column: Col) -> Ordering {
    let words = |x: &str, y: &str| x.to_lowercase().cmp(&y.to_lowercase());
    if let (Some(x), Some(y)) = (amount(a, column), amount(b, column)) {
        return y.total_cmp(&x);
    }
    match column {
        Col::Cpu => b.cpu.total_cmp(&a.cpu),
        Col::Gpu => b.gpu.unwrap_or(0.0).total_cmp(&a.gpu.unwrap_or(0.0)),
        Col::Memory => b.ram.cmp(&a.ram),
        Col::Disk => b.disk.cmp(&a.disk),
        Col::Private => b.info.private.cmp(&a.info.private),
        Col::CpuTime => b.info.cpu_time.cmp(&a.info.cpu_time),
        Col::Threads => b.info.threads.cmp(&a.info.threads),
        Col::Handles => b.info.handles.cmp(&a.info.handles),
        Col::Count => b.count.cmp(&a.count),
        Col::Started => b.info.started.cmp(&a.info.started),
        Col::KernelTime => b.info.kernel_time.cmp(&a.info.kernel_time),
        Col::Peak => b.info.peak.cmp(&a.info.peak),
        Col::PageFaults => b.info.page_faults.cmp(&a.info.page_faults),
        Col::ReadTotal => b.info.read.cmp(&a.info.read),
        Col::WrittenTotal => b.info.written.cmp(&a.info.written),
        Col::ReadRate => b.info.read_rate.cmp(&a.info.read_rate),
        Col::WriteRate => b.info.write_rate.cmp(&a.info.write_rate),
        Col::GpuMemory => b.info.gpu_memory.cmp(&a.info.gpu_memory),
        Col::Status => b.info.hung.cmp(&a.info.hung),
        Col::Npu => b
            .info
            .npu
            .unwrap_or(0.0)
            .total_cmp(&a.info.npu.unwrap_or(0.0)),
        Col::Pid => a.pid.cmp(&b.pid),
        Col::Session => a.info.session.cmp(&b.info.session),
        Col::Name | Col::Controls => words(&a.name, &b.name),
        _ => words(&value(a, column), &value(b, column)),
    }
}

impl Conn {
    pub(super) fn shown_columns(&self) -> Vec<(Col, &'static str, f32)> {
        let chosen = if self.settings.columns.is_empty() {
            DEFAULT_COLUMNS
        } else {
            &self.settings.columns
        };
        // In the order chosen, with any width set by hand.
        chosen
            .split(',')
            .filter_map(|name| COLUMNS.into_iter().find(|(_, n, _)| *n == name))
            .map(|(c, name, width)| (c, name, self.width_of(name).unwrap_or(width)))
            // Process counts mean nothing in a list of single processes.
            .filter(|(c, _, _)| *c != Col::Count || self.view() == View::Apps)
            .filter(|(c, _, _)| {
                *c != Col::Pid || self.view() != View::Apps || !self.expanded.is_empty()
            })
            .collect()
    }

    pub(super) fn view(&self) -> View {
        View::from_name(&self.settings.view)
    }

    /// The column sorted by, and whether it is turned around.
    fn sorting(&self) -> (Col, bool) {
        let (name, turned) = match self.settings.sort.strip_suffix(" reversed") {
            Some(name) => (name, true),
            None => (self.settings.sort.as_str(), false),
        };
        let column = if name == "Name" {
            Col::Name
        } else {
            COLUMNS
                .into_iter()
                .find(|(_, n, _)| *n == name)
                .map_or(Col::Cpu, |(c, _, _)| c)
        };
        (column, turned)
    }

    /// Stop or resume the list, so a row can be read before it moves.
    pub(super) fn freeze(&mut self, on: bool) {
        self.frozen = on.then(|| (self.apps.clone(), self.info.clone()));
    }

    fn source(&self) -> (&[PcApp], &HashMap<u32, Info>) {
        match &self.frozen {
            Some((apps, info)) => (apps, info),
            None => (&self.apps, &self.info),
        }
    }

    fn process_line(&self, app: &PcApp, proc: &conn_core::Proc, info: &HashMap<u32, Info>) -> Row {
        let info = info.get(&proc.pid).cloned().unwrap_or_default();
        let name = if info.description.is_empty() {
            app.name.clone()
        } else {
            info.description.clone()
        };
        // Many services share one host program, so say which ones.
        let hosted: Vec<&str> = self
            .services
            .iter()
            .filter(|s| s.pid == proc.pid && app.key.to_lowercase().contains("svchost"))
            .map(|s| s.display.as_str())
            .collect();
        let name = if hosted.is_empty() {
            name
        } else {
            format!("{name}: {}", hosted.join(", "))
        };
        // A browser is many processes, each with its own job.
        let name = match conn_core::marks::role(&info.command) {
            Some(role) => format!("{name} ({role})"),
            None => name,
        };
        Row {
            section: false,
            key: app.key.clone(),
            name,
            pid: Some(proc.pid),
            count: 0,
            kind: app.kind,
            cpu: proc.cpu,
            gpu: proc.gpu,
            ram: proc.ram,
            disk: proc.disk,
            depth: 0,
            open: None,
            info,
            parent: String::new(),
            children: 0,
            net: None,
            trend: 0.0,
            of: 0,
            window: None,
        }
    }

    fn app_line(&self, app: &PcApp, info: &HashMap<u32, Info>) -> Row {
        let found: Vec<&Info> = app.procs.iter().filter_map(|p| info.get(&p.pid)).collect();
        // The process with a window speaks for the app.
        let mut sum = found
            .iter()
            .find(|i| !i.title.is_empty())
            .or_else(|| found.first())
            .map(|i| (*i).clone())
            .unwrap_or_default();
        sum.private = found.iter().map(|i| i.private).sum();
        sum.cpu_time = found.iter().map(|i| i.cpu_time).sum();
        sum.threads = found.iter().map(|i| i.threads).sum();
        sum.handles = found.iter().map(|i| i.handles).sum();
        sum.kernel_time = found.iter().map(|i| i.kernel_time).sum();
        sum.peak = found.iter().map(|i| i.peak).sum();
        sum.page_faults = found.iter().map(|i| i.page_faults).sum();
        sum.read = found.iter().map(|i| i.read).sum();
        sum.read_rate = found.iter().map(|i| i.read_rate).sum();
        sum.write_rate = found.iter().map(|i| i.write_rate).sum();
        sum.gpu_engine = found
            .iter()
            .map(|i| i.gpu_engine.clone())
            .find(|e| !e.is_empty())
            .unwrap_or_default();
        sum.npu_engine = found
            .iter()
            .map(|i| i.npu_engine.clone())
            .find(|e| !e.is_empty())
            .unwrap_or_default();
        sum.written = found.iter().map(|i| i.written).sum();
        sum.hung = found.iter().any(|i| i.hung);
        sum.npu = found
            .iter()
            .filter_map(|i| i.npu)
            .reduce(|a, b| (a + b).min(100.0));
        if let Some(exe) = &app.exe {
            sum.path = exe.display().to_string();
        }
        Row {
            section: false,
            key: app.key.clone(),
            name: app.name.clone(),
            pid: None,
            count: app.procs.len(),
            kind: app.kind,
            cpu: app.cpu,
            gpu: app.gpu,
            ram: app.ram,
            disk: app.disk,
            depth: 0,
            open: Some(self.expanded.contains(&app.key)),
            info: sum,
            parent: String::new(),
            children: 0,
            net: self
                .net_use
                .get(&app.key)
                .map(|t| (t.received, t.sent, t.loopback)),
            trend: self.app_history.get(&app.key).map_or(0.0, |h| {
                h.iter().map(|p| p.0 + p.1).sum::<f32>() / h.len().max(1) as f32
            }),
            of: 0,
            window: None,
        }
    }

    fn fits(&self, row: &Row) -> bool {
        procs::matches(
            &self.filter,
            &Fields {
                name: &format!("{} {}", row.name, row.key),
                pid: row.pid,
                info: Some(&row.info),
            },
        )
    }

    /// Whether this app is kept out of the list.
    fn left_out(&self, app: &PcApp) -> bool {
        (self.settings.hide_windows && app.kind == Kind::Windows)
            || (self.settings.only_pinned && !self.pinned(&app.key))
            || self.settings.hide_rules.split(',').any(|rule| {
                let rule = rule.trim();
                !rule.is_empty()
                    && (app.key.eq_ignore_ascii_case(rule) || app.name.eq_ignore_ascii_case(rule))
            })
    }

    /// Fill in what a row learns from the other rows.
    fn finish(&self, mut rows: Vec<Row>, info: &HashMap<u32, Info>) -> Vec<Row> {
        let mut children: HashMap<u32, usize> = HashMap::new();
        for i in info.values() {
            *children.entry(i.parent).or_default() += 1;
        }
        let of = if self.settings.percent {
            self.reading.ram_total
        } else {
            0
        };
        for row in &mut rows {
            row.of = of;
            if let Some(pid) = row.pid {
                row.children = children.get(&pid).copied().unwrap_or(0);
                row.parent = info
                    .get(&row.info.parent)
                    .map(|parent| parent.description.clone())
                    .unwrap_or_default();
            }
        }
        rows
    }

    /// A line for each window of a process that has more than one.
    fn window_rows(line: &Row) -> Vec<Row> {
        if line.info.windows.len() < 2 {
            return Vec::new();
        }
        line.info
            .windows
            .iter()
            .map(|title| {
                let mut row = line.clone();
                row.depth = line.depth + 1;
                row.open = None;
                row.window = Some(title.clone());
                row
            })
            .collect()
    }

    fn rows(&self) -> Vec<Row> {
        let (_, info) = self.source();
        let rows = self.listed();
        self.finish(rows, info)
    }

    fn listed(&self) -> Vec<Row> {
        let (apps, info) = self.source();
        let (column, turned) = self.sorting();
        let compare = |a: &Row, b: &Row| {
            // Rows stay where they are while the pointer is over the list.
            if let Some(held) = &self.held {
                let at = |r: &Row| {
                    held.get(&(r.key.clone(), r.pid))
                        .copied()
                        .unwrap_or(usize::MAX)
                };
                let order = at(a).cmp(&at(b));
                if order != Ordering::Equal {
                    return order;
                }
            }
            let found = order(a, b, column)
                .then_with(|| a.key.cmp(&b.key))
                .then_with(|| a.pid.cmp(&b.pid));
            if turned { found.reverse() } else { found }
        };
        let apps = apps.iter().filter(|a| !self.left_out(a));
        match self.view() {
            View::Apps => {
                let mut groups: [Vec<(Row, &PcApp)>; 4] = Default::default();
                for app in apps {
                    let row = self.app_line(app, info);
                    let hit = self.fits(&row)
                        || app
                            .procs
                            .iter()
                            .any(|p| self.fits(&self.process_line(app, p, info)));
                    if !hit {
                        continue;
                    }
                    let windowed = app
                        .procs
                        .iter()
                        .any(|p| info.get(&p.pid).is_some_and(|i| !i.title.is_empty()));
                    let group = match (app.kind, windowed || info.is_empty()) {
                        _ if self.pinned(&app.key) => 0,
                        (Kind::Windows, _) => 3,
                        (_, true) => 1,
                        _ => 2,
                    };
                    groups[group].push((row, app));
                }
                let mut rows = Vec::new();
                for (title, mut group) in ["Pinned", "Apps", "Background", "Windows"]
                    .into_iter()
                    .zip(groups)
                {
                    if group.is_empty() {
                        continue;
                    }
                    group.sort_by(|a, b| compare(&a.0, &b.0));
                    rows.push(Row {
                        section: true,
                        key: String::new(),
                        name: title.to_owned(),
                        pid: None,
                        count: group.len(),
                        kind: Kind::App,
                        cpu: group.iter().map(|(r, _)| r.cpu).sum(),
                        gpu: None,
                        ram: group.iter().map(|(r, _)| r.ram).sum(),
                        disk: group.iter().map(|(r, _)| r.disk).sum(),
                        depth: 0,
                        open: None,
                        info: Info::default(),
                        parent: String::new(),
                        children: 0,
                        net: None,
                        trend: 0.0,
                        of: 0,
                        window: None,
                    });
                    for (row, app) in group {
                        let open = row.open == Some(true);
                        rows.push(row);
                        if open {
                            let mut lines: Vec<Row> = app
                                .procs
                                .iter()
                                .map(|p| {
                                    let mut line = self.process_line(app, p, info);
                                    line.depth = 1;
                                    line
                                })
                                .collect();
                            lines.sort_by(&compare);
                            for line in lines {
                                let windows = Self::window_rows(&line);
                                rows.push(line);
                                rows.extend(windows);
                            }
                        }
                    }
                }
                rows
            }
            view => {
                let lines: HashMap<u32, Row> = apps
                    .flat_map(|app| {
                        app.procs
                            .iter()
                            .map(|p| (p.pid, self.process_line(app, p, info)))
                    })
                    .collect();
                // A search shows plain matches, since a tree would hide them.
                if view == View::Tree && self.filter.is_empty() {
                    let nodes: Vec<Node> = lines
                        .values()
                        .map(|r| Node {
                            pid: r.pid.unwrap_or(0),
                            parent: r.info.parent,
                            started: r.info.started,
                        })
                        .collect();
                    procs::tree(&nodes, |a, b| compare(&lines[&a], &lines[&b]), &self.closed)
                        .into_iter()
                        .map(|line| {
                            let mut row = lines[&line.pid].clone();
                            row.depth = line.depth;
                            row.open = line.children.then(|| !self.closed.contains(&line.pid));
                            row
                        })
                        .collect()
                } else {
                    let mut rows: Vec<Row> = lines.into_values().filter(|r| self.fits(r)).collect();
                    rows.sort_by(&compare);
                    if view != View::Users {
                        return rows;
                    }
                    let mut users: std::collections::BTreeMap<String, Vec<Row>> =
                        Default::default();
                    for row in rows {
                        let user = match row.info.user.as_str() {
                            "" => "Not shown by Windows".to_owned(),
                            user => user.to_owned(),
                        };
                        users.entry(user).or_default().push(row);
                    }
                    let mut grouped = Vec::new();
                    for (user, rows) in users {
                        grouped.push(Row {
                            section: true,
                            key: String::new(),
                            name: user,
                            pid: None,
                            count: rows.len(),
                            kind: Kind::App,
                            cpu: rows.iter().map(|r| r.cpu).sum(),
                            gpu: None,
                            ram: rows.iter().map(|r| r.ram).sum(),
                            disk: rows.iter().map(|r| r.disk).sum(),
                            depth: 0,
                            open: None,
                            info: Info::default(),
                            parent: String::new(),
                            children: 0,
                            net: None,
                            trend: 0.0,
                            of: 0,
                            window: None,
                        });
                        grouped.extend(rows);
                    }
                    grouped
                }
            }
        }
    }

    fn process_row(
        &self,
        i: usize,
        row: &Row,
        columns: &[(Col, &'static str, f32)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        if row.section {
            return div()
                .flex_rtl()
                .items_center()
                .gap(px(10.))
                .h(px(ROW))
                .w_full()
                .px(px(10.))
                .border_b_1()
                .border_color(t.line)
                .child(strong(row.name.clone(), 13., t.acct))
                .child(text(
                    format!(
                        "{} {}, {:.1}% CPU, {}",
                        row.count,
                        if self.view() == View::Users {
                            "processes"
                        } else {
                            "apps"
                        },
                        row.cpu,
                        gigabytes(row.ram)
                    ),
                    12.,
                    t.t3,
                ))
                .into_any_element();
        }
        if let Some(title) = &row.window {
            let pid = row.pid;
            return div()
                .id(("window-row", i))
                .flex_rtl()
                .items_center()
                .gap(px(8.))
                .w_full()
                .h(px(ROW))
                .px(px(10.))
                .border_b_1()
                .border_color(t.line)
                .cursor_pointer()
                .hover(|s| s.bg(Theme::alpha(t.t1, 0.06)))
                .child(
                    div()
                        .w(px(f32::from(row.depth.min(12)) * 18.0 + 24.0))
                        .flex_none(),
                )
                .child(icon("window", 13., t.t3))
                .child(text(title.clone(), 12.5, t.t2).min_w_0().truncate())
                .on_press(cx.listener(move |this, _, _, cx| {
                    if let Some(pid) = pid {
                        this.send(Command::Tool(Tool::Window {
                            pid,
                            action: WindowAction::Front,
                        }));
                    }
                    cx.notify();
                }))
                .into_any_element();
        }
        let picked = Picked {
            key: row.key.clone(),
            pid: row.pid,
        };
        let on = self.picked.as_ref() == Some(&picked);
        let marked = self.marked.contains(&picked);
        let arrow = row.open.map(|open| {
            let (key, pid) = (row.key.clone(), row.pid);
            div()
                .id(("open", i))
                .flex_rtl()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(Theme::alpha(t.t1, 0.12)))
                .child(icon(if open { "down" } else { "chevron" }, 13., t.t3))
                .on_press(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    match pid {
                        Some(pid) => {
                            if !this.closed.remove(&pid) {
                                this.closed.insert(pid);
                            }
                        }
                        None => {
                            if !this.expanded.remove(&key) {
                                this.expanded.insert(key.clone());
                            }
                        }
                    }
                    cx.notify();
                }))
        });
        let tile = self.app_tile(&row.key, 24.);
        let indent = f32::from(row.depth.min(12)) * 18.0;
        let mut summary = self.limits(&row.key).summary();
        if self.blocked.contains_key(&row.key) {
            summary = format!("Partly blocked. {summary}");
        }
        let locked = match row.kind {
            Kind::Windows => Some("Windows"),
            Kind::Shield => Some("Security"),
            Kind::Game => Some("Protected game"),
            Kind::Conn => Some("Conn"),
            Kind::App => None,
        };
        let cells = columns.iter().map(|&(column, _, width)| {
            let cell = div()
                .flex_rtl()
                .flex_none()
                .items_center()
                .gap(px(7.))
                .w(px(width))
                .pr(px(10.));
            // Busier cells are tinted, so they stand out in a long list.
            let level = match column {
                Col::Cpu => row.cpu / 25.0,
                Col::Gpu => row.gpu.unwrap_or(0.0) / 25.0,
                Col::Memory => row.ram as f32 / (2u64 << 30) as f32,
                Col::Disk => row.disk as f32 / (50u64 << 20) as f32,
                _ => 0.0,
            };
            let cell = cell.when(self.settings.heat && level > 0.02, |el| {
                el.h_full()
                    .bg(Theme::alpha(t.acc, 0.05 + 0.30 * level.min(1.0)))
            });
            match column {
                Col::Controls => {
                    let (glyph, ink, words) = match locked {
                        Some(words) => ("lock", t.t3, words.to_owned()),
                        None if summary.is_empty() => ("controls", t.t3, "Neutral".to_owned()),
                        None => ("controls", t.acct, summary.clone()),
                    };
                    cell.pl(px(14.))
                        .child(icon(glyph, 14., ink))
                        .child(text(words, 12.5, ink).min_w_0().truncate())
                }
                Col::User
                | Col::Priority
                | Col::Title
                | Col::Description
                | Col::Company
                | Col::Version
                | Col::Path
                | Col::Command => cell
                    .pl(px(14.))
                    .child(text(value(row, column), 12.5, t.t2).min_w_0().truncate()),
                _ => cell
                    .justify_end()
                    .child(text(value(row, column), 13., t.t2)),
            }
        });
        div()
            .id(("process", i))
            .flex_rtl()
            .items_center()
            .w_full()
            .h(px(ROW))
            .px(px(10.))
            .border_b_1()
            .border_color(t.line)
            .cursor_pointer()
            .when(on || marked, |el| el.bg(t.well))
            .when(marked, |el| el.border_color(t.acc))
            .hover(|s| s.bg(Theme::alpha(t.t1, 0.06)))
            .on_press(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.modifiers().control {
                    // The row already open joins the first Ctrl+click.
                    if this.marked.is_empty()
                        && let Some(first) = this.picked.take()
                    {
                        this.marked.push(first);
                    }
                    match this.marked.iter().position(|m| *m == picked) {
                        Some(at) => {
                            this.marked.remove(at);
                        }
                        None => this.marked.push(picked.clone()),
                    }
                } else {
                    this.marked.clear();
                    this.picked = (this.picked.as_ref() != Some(&picked)).then(|| picked.clone());
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex_rtl()
                    .flex_1()
                    .min_w(px(NAME))
                    .items_center()
                    .gap(px(8.))
                    .when_else(
                        super::lang::right_to_left(),
                        |el| el.pr(px(indent)),
                        |el| el.pl(px(indent)),
                    )
                    .child(div().w(px(24.)).flex_none().children(arrow))
                    .child(tile)
                    .child(strong(row.name.clone(), 13., t.t1).min_w_0().truncate())
                    .when(row.pid.is_none() && self.marks_on("Growing"), |el| {
                        el.children(
                            self.growth_of(&row.key)
                                .map(|words| text(words, 11., t.acct)),
                        )
                    })
                    .when(
                        row.pid.is_none() && !self.note_of(&row.key).is_empty(),
                        |el| {
                            el.child(text(self.note_of(&row.key).to_owned(), 11.5, t.t3).truncate())
                        },
                    )
                    .when(row.info.hung && self.marks_on("Not responding"), |el| {
                        el.child(icon("hourglass", 13., t.bad))
                    })
                    .when(
                        self.marks_on("Suspended")
                            && (row.info.counters.suspended
                                || row.pid.is_some_and(|p| self.suspended.contains(&p))),
                        |el| el.child(icon("pause", 13., t.acct)),
                    )
                    .when(
                        row.info.elevated == Some(true) && self.marks_on("Admin"),
                        |el| el.child(icon("shield", 12., t.t3)),
                    )
                    .when(row.info.efficiency && self.marks_on("Efficiency"), |el| {
                        el.child(icon("leaf", 12., t.t3))
                    })
                    .when(row.info.arch == "x86" && self.marks_on("32-bit"), |el| {
                        el.child(text("32-bit", 11., t.t3))
                    })
                    .when(
                        row.info.signed == "Unsigned" && self.marks_on("Unsigned"),
                        |el| el.child(text("unsigned", 11., t.t3)),
                    )
                    .when(
                        row.info.signed == "Bad signature" && self.marks_on("Bad signature"),
                        |el| el.child(text("bad signature", 11., t.bad)),
                    )
                    .when(row.pid.is_none() && self.leftover(&row.key), |el| {
                        el.child(text("left running", 11., t.acct))
                    }),
            )
            .children(cells)
            .into_any_element()
    }

    fn heading(&self, columns: &[(Col, &'static str, f32)], cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let (sorted, turned) = self.sorting();
        let head = |i: usize, column: Col, label: &'static str, right: bool| {
            let on = sorted == column;
            div()
                .id(("sort", i))
                .flex_rtl()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .pr(px(10.))
                .when(right, |el| el.justify_end())
                .when(!right, |el| el.pl(px(14.)))
                .when(on, |el| {
                    el.child(icon(if turned { "upload" } else { "down" }, 12., t.acct))
                })
                .child(strong(label, 12., if on { t.acct } else { t.t3 }))
                .cursor_pointer()
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.settings.sort = if on && !turned {
                        format!("{label} reversed")
                    } else {
                        label.to_owned()
                    };
                    this.store_settings();
                    cx.notify();
                }))
        };
        let name = head(99, Col::Name, "Name", false).flex_1().min_w(px(NAME));
        let rest: Vec<_> = columns
            .iter()
            .enumerate()
            .map(|(i, &(column, label, width))| {
                let words = matches!(
                    column,
                    Col::User
                        | Col::Priority
                        | Col::Title
                        | Col::Description
                        | Col::Company
                        | Col::Version
                        | Col::Path
                        | Col::Command
                        | Col::Controls
                );
                head(i, column, label, !words).w(px(width))
            })
            .collect();
        div()
            .flex_rtl()
            .flex_none()
            .items_center()
            .h(px(34.))
            .px(px(10.))
            .border_b_1()
            .border_color(t.line)
            .child(name)
            .children(rest)
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let small = |id: &'static str, glyph: &str, label: &'static str, on: bool| {
            button(
                &t,
                id,
                glyph,
                label,
                if on { Look::Main } else { Look::Quiet },
            )
            .h(px(38.))
            .px(px(13.))
        };
        let view = View::ALL
            .iter()
            .position(|v| *v == self.view())
            .unwrap_or(0);
        let paused = self.frozen.is_some();
        div()
            .flex_rtl()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .child(
                self.search_box("Search: name, pid:, user:, cmd:")
                    .w(px(270.)),
            )
            .child(self.segments(
                "view",
                &["Apps", "Tree", "List", "Users", "Map"],
                view,
                58.,
                true,
                |this, i| {
                    this.settings.view = View::ALL[i].name().to_owned();
                    this.picked = None;
                    this.store_settings();
                },
                cx,
            ))
            .child(div().flex_1())
            .when(!self.marked.is_empty(), |el| {
                let pids = self.marked_pids();
                let many = self.marked.len();
                el.child(
                    small("end-many", "x", "End picked", true).on_press(cx.listener(
                        move |this, _, _, cx| {
                            if !pids.is_empty() {
                                this.dialog = Some(Dialog::End {
                                    pids: pids.clone(),
                                    name: format!("{many} picked rows"),
                                });
                                this.marked.clear();
                            }
                            cx.notify();
                        },
                    )),
                )
                .child(
                    small("drop-picks", "x_box", "Clear picks", false).on_press(cx.listener(
                        |this, _, _, cx| {
                            this.marked.clear();
                            cx.notify();
                        },
                    )),
                )
            })
            .child(
                small("columns", "layers", "Columns", self.panel == Panel::Columns).on_press(
                    cx.listener(|this, _, _, cx| {
                        this.panel = this.panel.toggle(Panel::Columns);
                        cx.notify();
                    }),
                ),
            )
            .child(
                small(
                    "freeze",
                    if paused { "play" } else { "pause" },
                    if paused { "Resume" } else { "Pause" },
                    paused,
                )
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.freeze(!paused);
                    cx.notify();
                })),
            )
            .child(
                small("tools", "gear", "Tools", self.panel == Panel::Tools).on_press(cx.listener(
                    |this, _, _, cx| {
                        this.panel = this.panel.toggle(Panel::Tools);
                        cx.notify();
                    },
                )),
            )
    }

    /// Ways to narrow what was typed.
    fn suggestions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let typed = self.filter.trim();
        if typed.is_empty() || typed.contains([':', '|', '\\', ' ']) {
            return None;
        }
        let number = typed.parse::<u32>().is_ok();
        let fields = [
            ("name:", true),
            ("user:", true),
            ("cmd:", true),
            ("path:", true),
            ("pid:", number),
        ];
        let chips = fields
            .into_iter()
            .filter(|(_, fits)| *fits)
            .enumerate()
            .map(|(i, (field, _))| {
                let full = format!("{field}{typed}");
                div()
                    .id(("suggest", i))
                    .h(px(26.))
                    .px(px(10.))
                    .flex_rtl()
                    .items_center()
                    .rounded(px(13.))
                    .border_1()
                    .border_color(t.line)
                    .cursor_pointer()
                    .child(text(full.clone(), 12., t.t2))
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.filter.clone_from(&full);
                        cx.notify();
                    }))
            });
        Some(
            div()
                .flex_rtl()
                .flex_none()
                .gap(px(6.))
                .children(chips)
                .into_any_element(),
        )
    }

    pub(super) fn columns_open(&self) -> bool {
        self.page == super::Page::Processes && self.panel == Panel::Columns
    }

    /// The column choices, over the page. A click outside or Esc closes them.
    pub(super) fn columns_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.columns_open() {
            return None;
        }
        let t = self.theme;
        let body = self.panel_row(cx)?;
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.panel = Panel::None;
            cx.notify();
        };
        let done = button(&t, "columns-done", "check", "Done", Look::Quiet)
            .h(px(32.))
            .on_press(cx.listener(move |this, _, _, cx| close(this, cx)));
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex_rtl()
                .items_center()
                .justify_center()
                .bg(t.veil)
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| close(this, cx)),
                )
                .child(
                    div()
                        .id("columns-popup")
                        .track_focus(&self.dialog_focus)
                        .w(px(760.))
                        .max_h(gpui::relative(0.86))
                        .overflow_y_scroll()
                        .flex_rtl()
                        .flex_col()
                        .gap(px(12.))
                        .p(px(20.))
                        .rounded(px(24.))
                        .bg(t.solid)
                        .border_1()
                        .border_color(t.line)
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex_rtl()
                                .items_center()
                                .child(strong("Columns", 20., t.t1).flex_1())
                                .child(done),
                        )
                        .child(body),
                )
                .into_any_element(),
        )
    }

    fn panel_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let strip = || {
            div()
                .flex_rtl()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .p(px(10.))
                .rounded(px(16.))
                .border_1()
                .border_color(t.line)
                .bg(t.well)
        };
        let small = |id: &'static str, glyph: &str, label: &'static str| {
            button(&t, id, glyph, label, Look::Quiet)
                .h(px(32.))
                .px(px(12.))
        };
        match self.panel {
            Panel::None => None,
            Panel::Columns => {
                let chosen = if self.settings.columns.is_empty() {
                    DEFAULT_COLUMNS.to_owned()
                } else {
                    self.settings.columns.clone()
                };
                let chips = COLUMNS.iter().enumerate().map(|(i, &(_, label, _))| {
                    let on = chosen.split(',').any(|c| c == label);
                    let chosen = chosen.clone();
                    div()
                        .id(("column", i))
                        .flex_rtl()
                        .items_center()
                        .gap(px(6.))
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(px(14.))
                        .border_1()
                        .border_color(if on { t.acc } else { t.line })
                        .cursor_pointer()
                        .when(on, |el| el.child(icon("check", 12., t.acct)))
                        .child(text(label, 12.5, if on { t.t1 } else { t.t3 }))
                        .on_press(cx.listener(move |this, _, _, cx| {
                            let mut list: Vec<&str> =
                                chosen.split(',').filter(|c| *c != label).collect();
                            if !on {
                                list.push(label);
                            }
                            this.settings.columns = list.join(",");
                            this.store_settings();
                            cx.notify();
                        }))
                });
                // Order and width of the columns on show.
                let shown: Vec<String> = chosen.split(',').map(str::to_owned).collect();
                let arranged = shown.iter().enumerate().filter_map(|(i, name)| {
                    let &(_, label, standard) = COLUMNS.iter().find(|(_, n, _)| n == name)?;
                    let width = self.width_of(label).unwrap_or(standard);
                    let act = |id: &'static str, glyph: &'static str, what: Arrange| {
                        let shown = shown.clone();
                        div()
                            .id((id, i))
                            .px(px(5.))
                            .py(px(3.))
                            .cursor_pointer()
                            .child(text(glyph, 13., t.acct))
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.arrange(shown.clone(), i, what, width);
                                cx.notify();
                            }))
                    };
                    Some(
                        div()
                            .flex_rtl()
                            .items_center()
                            .gap(px(2.))
                            .h(px(28.))
                            .px(px(6.))
                            .rounded(px(14.))
                            .border_1()
                            .border_color(t.line)
                            .child(act("earlier", "<", Arrange::Earlier))
                            .child(act("narrow", "-", Arrange::Narrower))
                            .child(text(label, 12.5, t.t2))
                            .child(act("widen", "+", Arrange::Wider))
                            .child(act("later", ">", Arrange::Later)),
                    )
                });
                Some(
                    strip()
                        .children(chips)
                        .child(
                            div()
                                .w_full()
                                .child(text("Order < > and width - +", 12., t.t3)),
                        )
                        .children(arranged)
                        .child(div().w_full().flex_rtl().gap(px(6.)).children([
                            small("fit", "layers", "Fit widths").on_press(cx.listener(
                                |this, _, _, cx| {
                                    this.fit_columns();
                                    cx.notify();
                                },
                            )),
                            small("reset-columns", "undo", "Reset").on_press(cx.listener(
                                |this, _, _, cx| {
                                    this.settings.columns.clear();
                                    this.settings.widths.clear();
                                    this.settings.sort.clear();
                                    this.store_settings();
                                    cx.notify();
                                },
                            )),
                        ]))
                        .child(div().w_full().child(text("Marks", 12., t.t3)))
                        .children(MARKS.iter().enumerate().map(|(i, &mark)| {
                            let on = self.marks_on(mark);
                            chip(&t, ("mark", i), mark, on).on_press(cx.listener(
                                move |this, _, _, cx| {
                                    this.settings.marks_off =
                                        toggled(&this.settings.marks_off, mark, !on);
                                    this.store_settings();
                                    cx.notify();
                                },
                            ))
                        }))
                        .child(div().w_full().child(text("Show", 12., t.t3)))
                        .child(
                            chip(
                                &t,
                                ("show-as", 0),
                                "Memory as a share",
                                self.settings.percent,
                            )
                            .on_press(cx.listener(|this, _, _, cx| {
                                this.settings.percent = !this.settings.percent;
                                this.store_settings();
                                cx.notify();
                            })),
                        )
                        .children(
                            [
                                ("", "Details when picked"),
                                ("always", "Details always"),
                                ("hidden", "No details"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (value, label))| {
                                let on = self.settings.details_mode == value;
                                chip(&t, ("pane", i), label, on).on_press(cx.listener(
                                    move |this, _, _, cx| {
                                        this.settings.details_mode = value.to_owned();
                                        this.store_settings();
                                        cx.notify();
                                    },
                                ))
                            }),
                        )
                        .into_any_element(),
                )
            }
            Panel::Tools => {
                let hide = self.settings.hide_windows;
                Some(
                    strip()
                        .child(small("run", "play", "Run a program").on_press(cx.listener(
                            |this, _, _, cx| {
                                this.input.clear();
                                this.dialog = Some(Dialog::Run { who: 0, all: false });
                                cx.notify();
                            },
                        )))
                        .child(small("run-as", "play", "Run as another user").on_press(
                            cx.listener(|this, _, _, cx| {
                                this.input.clear();
                                this.dialog = Some(Dialog::RunOther);
                                cx.notify();
                            }),
                        ))
                        .child(
                            small("locks", "lock", "What is using a file or folder?").on_press(
                                cx.listener(|this, _, _, cx| {
                                    this.input.clear();
                                    this.dialog = Some(Dialog::FindLock);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            small("shell", "undo", "Restart Explorer").on_press(cx.listener(
                                |this, _, _, cx| {
                                    this.dialog = Some(Dialog::RestartExplorer);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(small("open-all", "down", "Open all").on_press(cx.listener(
                            |this, _, _, cx| {
                                this.expanded = this.apps.iter().map(|a| a.key.clone()).collect();
                                this.closed.clear();
                                cx.notify();
                            },
                        )))
                        .child(
                            small("close-all", "chevron", "Close all").on_press(cx.listener(
                                |this, _, _, cx| {
                                    this.expanded.clear();
                                    this.closed = this
                                        .info
                                        .values()
                                        .map(|i| i.parent)
                                        .filter(|p| this.info.contains_key(p))
                                        .collect();
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            small(
                                "hide-windows",
                                if hide { "check" } else { "window" },
                                "Hide Windows processes",
                            )
                            .on_press(cx.listener(
                                move |this, _, _, cx| {
                                    this.settings.hide_windows = !hide;
                                    this.store_settings();
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            small(
                                "only-pinned",
                                if self.settings.only_pinned {
                                    "check"
                                } else {
                                    "upload"
                                },
                                "Only pinned",
                            )
                            .on_press(cx.listener(|this, _, _, cx| {
                                this.settings.only_pinned = !this.settings.only_pinned;
                                this.store_settings();
                                cx.notify();
                            })),
                        )
                        .child(small("hide-list", "x_box", "Hidden programs").on_press(
                            cx.listener(|this, _, _, cx| {
                                this.input = this.settings.hide_rules.clone();
                                this.dialog = Some(Dialog::Words(Words::HideRules));
                                cx.notify();
                            }),
                        ))
                        .child(
                            small(
                                "ask-end",
                                if self.settings.no_ask_end {
                                    "x_box"
                                } else {
                                    "check"
                                },
                                "Ask before ending",
                            )
                            .on_press(cx.listener(|this, _, _, cx| {
                                this.settings.no_ask_end = !this.settings.no_ask_end;
                                this.store_settings();
                                cx.notify();
                            })),
                        )
                        .child(
                            small("pick-window", "window", "Drag to a window").on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.notice = Some(
                                        "Keep the button held, move over a window and let go."
                                            .to_owned(),
                                    );
                                    this.send(Command::Tool(Tool::PickWindow));
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(small("file-manager", "folder", "File manager").on_press(
                            cx.listener(|this, _, _, cx| {
                                this.input = this.settings.file_manager.clone();
                                this.dialog = Some(Dialog::Words(Words::FileManager));
                                cx.notify();
                            }),
                        ))
                        .child(small("accounts", "shield", "Manage accounts").on_press(
                            cx.listener(|this, _, _, cx| {
                                this.send(Command::Tool(Tool::Run {
                                    line: "ms-settings:otherusers".to_owned(),
                                    admin: false,
                                }));
                                cx.notify();
                            }),
                        ))
                        .child(
                            small("export", "download", "Export CSV").on_press(cx.listener(
                                |this, _, _, cx| {
                                    this.export();
                                    cx.notify();
                                },
                            )),
                        )
                        .into_any_element(),
                )
            }
        }
    }

    /// The pane for the picked row: its facts and what can be done with it.
    /// The hardware list, with a way to copy it and a few things worth knowing.
    fn this_pc_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let list = self.this_pc();
        let all = list
            .iter()
            .map(|(name, words)| format!("{name}: {words}"))
            .collect::<Vec<_>>()
            .join("\n");
        let lines = list.into_iter().map(|(name, words)| {
            div()
                .flex_rtl()
                .gap(px(10.))
                .py(px(5.))
                .border_b_1()
                .border_color(t.line)
                .child(text(name, 12., t.t3).w(px(92.)).flex_none())
                .child(text(words, 12.5, t.t1).flex_1().min_w_0())
        });
        card(&t)
            .w(px(330.))
            .flex_none()
            .h_full()
            .p(px(14.))
            .gap(px(10.))
            .child(strong("This PC", 16., t.t1).pb(px(4.)))
            .child(
                div().flex_rtl().child(
                    button(&t, "copy-specs", "save", "Copy specs", Look::Quiet)
                        .h(px(32.))
                        .on_press(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(all.clone()));
                            this.notice = Some("Copied. It has no serial numbers.".to_owned());
                            cx.notify();
                        })),
                ),
            )
            .child(
                div()
                    .id("this-pc")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(lines)
                    .child(
                        text(
                            "Click a row for its details. Ctrl-click picks several. Ctrl+Z takes back the last change.",
                            12.,
                            t.t3,
                        )
                        .pt(px(8.)),
                    ),
            )
            .into_any_element()
    }

    fn details(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        if self.settings.details_mode == "hidden" {
            return None;
        }
        if self.marked.len() > 1 {
            return Some(self.many(cx));
        }
        let (apps, info) = self.source();
        // "Always" shows this PC until something is picked.
        let Some(picked) = self.picked.clone() else {
            return (self.settings.details_mode == "always").then(|| self.this_pc_pane(cx));
        };
        let app = apps.iter().find(|a| a.key == picked.key)?;
        let row = match picked.pid {
            Some(pid) => self.process_line(app, app.procs.iter().find(|p| p.pid == pid)?, info),
            None => self.app_line(app, info),
        };
        // The process that actions on a whole app are aimed at.
        let lead = picked.pid.or_else(|| {
            app.procs
                .iter()
                .find(|p| info.get(&p.pid).is_some_and(|i| !i.title.is_empty()))
                .or(app.procs.first())
                .map(|p| p.pid)
        })?;
        let mut facts: Vec<(&str, String)> = Vec::new();
        let mut fact = |label: &'static str, words: String| {
            if !words.is_empty() {
                facts.push((label, words));
            }
        };
        match picked.pid {
            Some(pid) => {
                fact("PID", pid.to_string());
                fact(
                    "Parent",
                    match info.get(&row.info.parent) {
                        Some(parent) => format!("{} ({})", parent.description, parent.pid),
                        None => number(u64::from(row.info.parent)),
                    },
                );
            }
            None => fact("Processes", app.procs.len().to_string()),
        }
        let services: Vec<&str> = app
            .procs
            .iter()
            .filter(|p| picked.pid.is_none_or(|pid| pid == p.pid))
            .flat_map(|p| {
                self.services
                    .iter()
                    .filter(move |s| s.pid == p.pid)
                    .map(|s| s.display.as_str())
            })
            .collect();
        fact("Services", services.join(", "));
        fact("Signed by", row.info.signer.clone());
        fact("Your note", self.note_of(&app.key).to_owned());
        if let Some(words) = self.growth_of(&app.key) {
            fact("Growth", format!("{words} for ten minutes"));
        }
        for column in [
            Col::Status,
            Col::User,
            Col::Cpu,
            Col::CpuTime,
            Col::Gpu,
            Col::Memory,
            Col::Private,
            Col::Disk,
            Col::Threads,
            Col::Handles,
            Col::Peak,
            Col::KernelTime,
            Col::PageFaults,
            Col::ReadTotal,
            Col::WrittenTotal,
            Col::Priority,
            Col::Arch,
            Col::Admin,
            Col::Started,
            Col::Title,
            Col::Company,
            Col::Version,
            Col::Path,
            Col::Command,
        ] {
            let label = COLUMNS
                .iter()
                .find(|(c, _, _)| *c == column)
                .map_or("", |(_, n, _)| n);
            fact(label, value(&row, column));
        }

        // The last half minute of the whole app.
        let history = self.app_history.get(&app.key);
        let trace = |of: &dyn Fn(&(f32, f32, u64)) -> f32, top: f32| {
            let values: Vec<f32> = history
                .map(|h| h.iter().map(|p| of(p) / top).collect())
                .unwrap_or_default();
            spaced(&values, 1.0, self.glide())
        };
        let top = |of: &dyn Fn(&(f32, f32, u64)) -> f32, least: f32| {
            history.map_or(least, |h| h.iter().map(of).fold(least, f32::max)) * 1.15
        };
        let chart = |label: &'static str, line: Vec<(f32, f32)>| {
            div()
                .flex_rtl()
                .flex_col()
                .flex_1()
                .gap(px(2.))
                .child(text(label, 11.5, t.t3))
                .child(
                    div()
                        .h(px(36.))
                        .child(area(line, 29.0, Theme::alpha(t.acc, 0.18), t.acc)),
                )
        };
        let cpu_top = top(&|p| p.0, 5.0);
        let ram_top = top(&|p| p.2 as f32, 1.0);
        let charts = div()
            .flex_rtl()
            .gap(px(8.))
            .child(chart("CPU", trace(&|p| p.0, cpu_top)))
            .child(chart("Memory", trace(&|p| p.2 as f32, ram_top)));

        let small = |id: &'static str, glyph: &str, label: &'static str| {
            button(&t, id, glyph, label, Look::Quiet)
                .h(px(32.))
                .px(px(11.))
        };
        // Windows, security software, protected games and Conn are only looked at.
        let changeable = app.kind == Kind::App;
        let mut actions = div().flex_rtl().flex_wrap().gap(px(6.));
        if changeable {
            let name = row.name.clone();
            let key = app.key.clone();
            let pid = picked.pid;
            actions = actions.child(small("end", "x", "End task").on_press(cx.listener(
                move |this, event: &ClickEvent, _, cx| {
                    // Shift skips the question, as does switching it off.
                    let skip = this.settings.no_ask_end || event.modifiers().shift;
                    match pid {
                        Some(pid) if skip => {
                            this.note(&format!("Ended {name}"));
                            this.send(Command::End(vec![pid]));
                            this.picked = None;
                        }
                        Some(pid) => {
                            this.dialog = Some(Dialog::End {
                                pids: vec![pid],
                                name: name.clone(),
                            });
                        }
                        None => this.ask_close(&key),
                    }
                    cx.notify();
                },
            )));
            // Every process below, leaving out any that must not be ended.
            let nodes: Vec<Node> = apps
                .iter()
                .flat_map(|a| &a.procs)
                .filter_map(|p| info.get(&p.pid))
                .map(|i| Node {
                    pid: i.pid,
                    parent: i.parent,
                    started: i.started,
                })
                .collect();
            let below = procs::descendants(&nodes, lead);
            if !below.is_empty() {
                let pids: Vec<u32> = std::iter::once(lead)
                    .chain(below)
                    .filter(|pid| {
                        apps.iter()
                            .find(|a| a.procs.iter().any(|p| p.pid == *pid))
                            .is_some_and(|a| a.kind == Kind::App)
                    })
                    .collect();
                let name = row.name.clone();
                actions = actions.child(small("tree", "x_box", "End tree").on_press(cx.listener(
                    move |this, _, _, cx| {
                        this.dialog = Some(Dialog::End {
                            pids: pids.clone(),
                            name: name.clone(),
                        });
                        cx.notify();
                    },
                )));
            }
        }
        if changeable {
            let on = self.suspended.contains(&lead);
            actions = actions.child(
                small(
                    "suspend",
                    if on { "play" } else { "pause" },
                    if on { "Resume" } else { "Suspend" },
                )
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.send(Command::Tool(Tool::Suspend { pid: lead, on: !on }));
                    cx.notify();
                })),
            );
        }
        let key = app.key.clone();
        actions = actions.child(small("go", "controls", "Controls").on_press(cx.listener(
            move |this, _, _, cx| {
                this.selected.clone_from(&key);
                this.open(Page::Controls);
                cx.notify();
            },
        )));
        if !row.info.path.is_empty() {
            let path = std::path::PathBuf::from(&row.info.path);
            actions = actions.child(small("folder", "folder", "Open folder").on_press(
                cx.listener(move |this, _, _, cx| {
                    this.show_path(&path);
                    cx.notify();
                }),
            ));
        }
        let copy = |id: &'static str, label: &'static str, words: String| {
            small(id, "save", label).on_press(cx.listener(move |_, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(words.clone()));
            }))
        };
        if !row.info.path.is_empty() {
            actions = actions.child(copy("copy-path", "Copy path", row.info.path.clone()));
        }
        if !row.info.command.is_empty() {
            actions = actions.child(copy(
                "copy-command",
                "Copy command",
                row.info.command.clone(),
            ));
        }
        let all = facts
            .iter()
            .map(|(label, words)| format!("{label}: {words}"))
            .collect::<Vec<_>>()
            .join("\n");
        actions = actions.child(copy(
            "copy-all",
            "Copy details",
            format!("{}\n{all}", row.name),
        ));
        if !row.info.title.is_empty() {
            let window = |id: &'static str, glyph: &str, label: &'static str, action| {
                small(id, glyph, label).on_press(cx.listener(move |this, _, _, cx| {
                    this.send(Command::Tool(Tool::Window { pid: lead, action }));
                    cx.notify();
                }))
            };
            actions = actions
                .child(copy("copy-title", "Copy title", row.info.title.clone()))
                .child(window("front", "window", "Show", WindowAction::Front))
                .child(window("restore", "undo", "Restore", WindowAction::Restore))
                .child(window("min", "down", "Minimize", WindowAction::Minimize))
                .child(window("max", "upload", "Maximize", WindowAction::Maximize));
            if changeable {
                actions = actions.child(window(
                    "close-window",
                    "x",
                    "Close window",
                    WindowAction::Close,
                ));
            }
        }
        if app.kind == Kind::App {
            let name = row.name.clone();
            actions =
                actions
                    .child(
                        small("modules", "layers", "Libraries").on_press(cx.listener(
                            move |this, _, _, cx| {
                                this.send(Command::Tool(Tool::Modules(lead)));
                                cx.notify();
                            },
                        )),
                    )
                    .child(small("handles", "lock", "Open files and handles").on_press(
                        cx.listener(move |this, _, _, cx| {
                            this.send(Command::Tool(Tool::Handles(lead)));
                            cx.notify();
                        }),
                    ))
                    .child(small("dump", "disk", "Memory dump").on_press(cx.listener(
                        move |this, _, _, cx| {
                            this.dialog = Some(Dialog::Dump {
                                pid: lead,
                                name: name.clone(),
                            });
                            cx.notify();
                        },
                    )));
        }

        let pinned = self.pinned(&app.key);
        let key = app.key.clone();
        actions = actions.child(
            small("pin", "upload", if pinned { "Unpin" } else { "Pin to top" }).on_press(
                cx.listener(move |this, _, _, cx| {
                    this.pin(&key, !pinned);
                    cx.notify();
                }),
            ),
        );
        let key = app.key.clone();
        actions = actions.child(small("note", "save", "Note").on_press(cx.listener(
            move |this, _, _, cx| {
                this.input = this.note_of(&key).to_owned();
                this.dialog = Some(Dialog::Note { key: key.clone() });
                cx.notify();
            },
        )));
        actions = actions.child(small("threads", "layers", "Threads").on_press(cx.listener(
            move |this, _, _, cx| {
                this.send(Command::Tool(Tool::Threads(lead)));
                cx.notify();
            },
        )));
        if !row.info.path.is_empty() {
            let path = row.info.path.clone();
            actions = actions.child(small("signed", "shield", "Check signature").on_press(
                cx.listener(move |this, _, _, cx| {
                    this.send(Command::Tool(Tool::Signature(path.clone())));
                    cx.notify();
                }),
            ));
        }
        // Another user's Windows session can be signed out.
        let own = info.get(&std::process::id()).map(|i| i.session);
        let session = info.get(&lead).map_or(0, |i| i.session);
        if app.kind == Kind::App {
            actions = actions.child(small("debug", "gear", "Attach debugger").on_press(
                cx.listener(move |this, _, _, cx| {
                    this.send(Command::Tool(Tool::Debug(lead)));
                    cx.notify();
                }),
            ));
            if self.growth_of(&app.key).is_some() {
                let key = app.key.clone();
                actions = actions.child(small("ignore", "x_box", "Ignore growth").on_press(
                    cx.listener(move |this, _, _, cx| {
                        this.settings.ignore_growth =
                            toggled(&this.settings.ignore_growth, &key, true);
                        this.store_settings();
                        cx.notify();
                    }),
                ));
            }
        }
        if session != 0 && own.is_some_and(|own| own != session) {
            let user = row.info.user.clone();
            actions = actions.child(small("sign-out", "power", "Sign out user").on_press(
                cx.listener(move |this, _, _, cx| {
                    this.dialog = Some(Dialog::SignOut {
                        session,
                        user: user.clone(),
                    });
                    cx.notify();
                }),
            ));
        }

        // One process's Windows priority. ALL OFF puts it back.
        let priority = changeable.then(|| {
            // What Windows calls each, the button's word and the level.
            const CLASSES: [(&str, &str, usize); 5] = [
                ("Low", "Low", 0),
                ("Below normal", "Below", 1),
                ("Normal", "Normal", 2),
                ("Above normal", "Above", 3),
                ("High", "High", 4),
            ];
            let now = info.get(&lead).map_or("", |i| i.priority);
            div()
                .flex_rtl()
                .items_center()
                .gap(px(4.))
                .child(text("Priority", 12., t.t3).flex_1())
                .children(
                    CLASSES
                        .iter()
                        .enumerate()
                        .map(|(i, &(name, short, level))| {
                            let on = now == name;
                            div()
                                .id(("priority", i))
                                .px(px(7.))
                                .py(px(4.))
                                .rounded(px(9.))
                                .border_1()
                                .border_color(if on { t.acc } else { t.line })
                                .cursor_pointer()
                                .child(text(short, 11.5, if on { t.t1 } else { t.t3 }))
                                .on_press(cx.listener(move |this, _, _, cx| {
                                    this.send(Command::Tool(Tool::Priority { pid: lead, level }));
                                    cx.notify();
                                }))
                        }),
                )
        });

        // A click on a fact copies its value.
        let lines = facts.into_iter().enumerate().map(|(i, (label, words))| {
            let value = words.clone();
            div()
                .id(("fact", i))
                .cursor_pointer()
                .hover(|s| s.bg(Theme::alpha(t.t1, 0.06)))
                .on_press(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                    this.notice = Some("Copied".to_owned());
                    cx.notify();
                }))
                .flex_rtl()
                .gap(px(10.))
                .py(px(5.))
                .border_b_1()
                .border_color(t.line)
                .child(text(label, 12., t.t3).w(px(92.)).flex_none())
                .child(text(words, 12.5, t.t1).flex_1().min_w_0())
        });
        Some(
            card(&t)
                .w(px(330.))
                .flex_none()
                .h_full()
                .p(px(14.))
                .gap(px(10.))
                .child(
                    div()
                        .flex_rtl()
                        .items_center()
                        .gap(px(10.))
                        .child(self.app_tile(&app.key, 34.))
                        .child(
                            strong(row.name.clone(), 15., t.t1)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(
                            div()
                                .id("details-close")
                                .cursor_pointer()
                                .child(icon("x", 15., t.t3))
                                .on_press(cx.listener(|this, _, _, cx| {
                                    this.picked = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    // Everything under the name scrolls, so a short window
                    // still reaches every fact.
                    div()
                        .id("facts")
                        .flex_rtl()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .gap(px(10.))
                        .overflow_y_scroll()
                        .child(charts.flex_none())
                        .child(actions.flex_none())
                        .children(priority.map(|p| p.flex_none()))
                        .child(div().flex_rtl().flex_col().flex_none().children(lines)),
                )
                .into_any_element(),
        )
    }

    pub(super) fn processes(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let rows = self.rows();
        let columns = self.shown_columns();
        let width = columns.iter().map(|c| c.2).sum::<f32>() + NAME + 20.0;
        let header = self.heading(&columns, cx);
        let count = rows.len();
        let list = uniform_list(
            "process-list",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| rows.get(i).map(|r| this.process_row(i, r, &columns, cx)))
                    .collect::<Vec<_>>()
            }),
        )
        .size_full();
        // Many columns scroll sideways instead of squeezing the names away.
        let counted: usize = self.apps.iter().map(|a| a.procs.len()).sum();
        let status = format!(
            "{counted} processes in {} apps. CPU {:.0}%, memory {}. Ctrl+click picks several.",
            self.apps.len(),
            self.reading.cpu,
            gigabytes(self.reading.ram),
        );
        let table = card(&t).flex_1().min_w_0().min_h_0().p(px(6.)).child(
            div()
                .id("process-table")
                .flex_rtl()
                .size_full()
                .overflow_x_scroll()
                .child(
                    div()
                        .flex_rtl()
                        .flex_col()
                        .flex_1()
                        .h_full()
                        .min_w(px(width))
                        .child(header)
                        .child(div().flex_1().min_h_0().child(list)),
                ),
        );
        let table = div()
            .id("held")
            .flex_rtl()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.hold(*over);
                cx.notify();
            }))
            .child(table);
        let main = if self.view() == View::Map {
            self.map(cx).into_any_element()
        } else {
            table.into_any_element()
        };
        div()
            .id("processes")
            .flex_rtl()
            .flex_col()
            .size_full()
            .gap(px(10.))
            // A file or folder dropped here: what is using it?
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    let path = path.display().to_string();
                    this.send(Command::Tool(Tool::Locks(path)));
                    cx.notify();
                }
            }))
            .child(self.toolbar(cx))
            .children(self.suggestions(cx))
            // Columns opens as a popup over the page; Tools stays a row.
            .children(
                (self.panel == Panel::Tools)
                    .then(|| self.panel_row(cx))
                    .flatten(),
            )
            .child(
                div()
                    .flex_rtl()
                    .flex_1()
                    .min_h_0()
                    .gap(px(10.))
                    .child(main)
                    .children(self.details(cx)),
            )
            .child(text(status, 12., t.t3))
            .into_any_element()
    }

    pub(super) fn pinned(&self, key: &str) -> bool {
        self.settings.pins.split('|').any(|p| p == key)
    }

    fn pin(&mut self, key: &str, on: bool) {
        let mut pins: Vec<&str> = self
            .settings
            .pins
            .split('|')
            .filter(|p| !p.is_empty() && *p != key)
            .collect();
        if on {
            pins.push(key);
        }
        self.settings.pins = pins.join("|");
        self.store_settings();
    }

    /// Two small switches for a row of another page: keep it at the top, and
    /// write a few words about it.
    pub(super) fn pin_and_note(
        &self,
        id: usize,
        key: String,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 2] {
        let t = self.theme;
        let pinned = self.pinned(&key);
        let noted = !self.note_of(&key).is_empty();
        let small = |name: &'static str, glyph: &str, lit: bool| {
            div()
                .id((name, id))
                .flex_rtl()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded(px(9.))
                .cursor_pointer()
                .when(lit, |el| el.bg(t.well))
                .hover(|s| s.bg(Theme::alpha(t.t1, 0.1)))
                .child(icon(glyph, 13., if lit { t.acct } else { t.t3 }))
        };
        let other = key.clone();
        [
            small("pin", "pin", pinned)
                .on_press(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let on = !this.pinned(&key);
                    this.pin(&key, on);
                    cx.notify();
                }))
                .into_any_element(),
            small("note", "note", noted)
                .on_press(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.input = this.note_of(&other).to_owned();
                    this.dialog = Some(Dialog::Note { key: other.clone() });
                    cx.notify();
                }))
                .into_any_element(),
        ]
    }

    pub(super) fn note_of(&self, key: &str) -> &str {
        self.settings
            .notes
            .split('|')
            .find_map(|entry| entry.split_once(':').filter(|(k, _)| *k == key))
            .map_or("", |(_, note)| note)
    }

    /// Keep a note about an app, or drop it when empty.
    pub(super) fn set_note(&mut self, key: &str, note: &str) {
        let mut notes: Vec<String> = self
            .settings
            .notes
            .split('|')
            .filter(|e| !e.is_empty() && e.split(':').next() != Some(key))
            .map(str::to_owned)
            .collect();
        // These two marks hold the list together.
        let note = note.replace(['|', '\n', '\r'], " ");
        if !note.trim().is_empty() {
            notes.push(format!("{key}:{}", note.trim()));
        }
        self.settings.notes = notes.join("|");
        self.store_settings();
    }

    /// Keep the list's order while the pointer is over it.
    fn hold(&mut self, on: bool) {
        self.held = None;
        if on {
            let order = self
                .rows()
                .iter()
                .filter(|r| !r.section)
                .enumerate()
                .map(|(i, r)| ((r.key.clone(), r.pid), i))
                .collect();
            self.held = Some(order);
        }
    }

    /// The ids of every process in the rows picked together, leaving out any
    /// that must not be ended.
    fn marked_pids(&self) -> Vec<u32> {
        let (apps, _) = self.source();
        let mut pids: Vec<u32> = self
            .marked
            .iter()
            .filter_map(|m| apps.iter().find(|a| a.key == m.key).map(|a| (m, a)))
            .filter(|(_, a)| a.kind == Kind::App)
            .flat_map(|(m, a)| {
                a.procs
                    .iter()
                    .map(|p| p.pid)
                    .filter(move |pid| m.pid.is_none_or(|one| one == *pid))
            })
            .collect();
        pids.sort_unstable();
        pids.dedup();
        pids
    }

    /// The pane for several picked rows: what they use together, and what can
    /// be done to all of them.
    fn many(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (apps, _) = self.source();
        let pids = self.marked_pids();
        let procs: Vec<&conn_core::Proc> = apps
            .iter()
            .flat_map(|a| &a.procs)
            .filter(|p| pids.contains(&p.pid))
            .collect();
        let small = |id: &'static str, glyph: &str, label: &'static str| {
            button(&t, id, glyph, label, Look::Quiet)
                .h(px(32.))
                .px(px(11.))
        };
        let act =
            |id: &'static str, glyph: &'static str, label: &'static str, tool: fn(u32) -> Tool| {
                let pids = pids.clone();
                small(id, glyph, label).on_press(cx.listener(move |this, _, _, cx| {
                    for pid in &pids {
                        this.send(Command::Tool(tool(*pid)));
                    }
                    cx.notify();
                }))
            };
        card(&t)
            .w(px(340.))
            .flex_none()
            .p(px(16.))
            .gap(px(10.))
            .child(strong(
                format!("{} rows picked", self.marked.len()),
                17.,
                t.t1,
            ))
            .child(text(
                format!(
                    "{} processes, {:.1}% CPU, {}",
                    procs.len(),
                    procs.iter().map(|p| p.cpu).sum::<f32>(),
                    gigabytes(procs.iter().map(|p| p.ram).sum()),
                ),
                13.,
                t.t2,
            ))
            .child(
                div()
                    .flex_rtl()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(act("suspend-many", "pause", "Suspend", |pid| {
                        Tool::Suspend { pid, on: true }
                    }))
                    .child(act("resume-many", "play", "Resume", |pid| Tool::Suspend {
                        pid,
                        on: false,
                    }))
                    .child(act("low-many", "down", "Low priority", |pid| {
                        Tool::Priority { pid, level: 0 }
                    }))
                    .child(act("normal-many", "check", "Normal priority", |pid| {
                        Tool::Priority { pid, level: 2 }
                    }))
                    .child(act("high-many", "upload", "High priority", |pid| {
                        Tool::Priority { pid, level: 4 }
                    })),
            )
            .child(text(
                "End picked is above the list. ALL OFF undoes suspending and priority.",
                11.5,
                t.t3,
            ))
            .into_any_element()
    }

    /// Open the list at a program by its name.
    pub(super) fn go_to(&mut self, name: &str) {
        self.filter = name.to_owned();
        self.open(Page::Processes);
    }

    /// Make every column as wide as its longest words.
    fn fit_columns(&mut self) {
        let rows = self.rows();
        let widths: Vec<String> = self
            .shown_columns()
            .into_iter()
            .map(|(column, label, _)| {
                let longest = rows
                    .iter()
                    .filter(|r| !r.section)
                    .map(|r| value(r, column).chars().count())
                    .chain([label.chars().count() + 2])
                    .max()
                    .unwrap_or(8);
                let width = (longest as f32 * 7.2 + 28.0).clamp(WIDTHS.0, WIDTHS.1);
                format!("{label}:{width:.0}")
            })
            .collect();
        self.settings.widths = widths.join("|");
        self.store_settings();
    }

    /// Boxes whose areas follow each app's memory or processor use.
    fn map(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let by = self.settings.map_by.as_str();
        let chosen = match by {
            "cpu" => 1,
            "both" => 2,
            _ => 0,
        };
        let mut column = div()
            .flex_rtl()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(8.))
            .child(self.segments(
                "map-by",
                &["Memory", "CPU", "Both"],
                chosen,
                76.,
                true,
                |this, i| {
                    this.settings.map_by = ["", "cpu", "both"][i.min(2)].to_owned();
                    this.store_settings();
                },
                cx,
            ));
        let mut maps = div().flex_rtl().flex_1().min_h_0().gap(px(10.));
        if by != "cpu" {
            maps = maps.child(self.boxes(false, cx));
        }
        if by == "cpu" || by == "both" {
            maps = maps.child(self.boxes(true, cx));
        }
        column = column.child(maps);
        card(&t)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(px(10.))
            .child(column)
    }

    /// One area chart, with what is not used and the small apps together.
    fn boxes(&self, by_cpu: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let (apps, _) = self.source();
        let mut shown: Vec<&PcApp> = apps
            .iter()
            .filter(|a| !self.left_out(a))
            .filter(|a| {
                self.filter.is_empty()
                    || a.name.to_lowercase().contains(&self.filter.to_lowercase())
            })
            .collect();
        let size = |a: &PcApp| if by_cpu { a.cpu } else { a.ram as f32 };
        shown.sort_by(|a, b| size(b).total_cmp(&size(a)));
        let rest: f32 = shown.iter().skip(40).map(|a| size(a)).sum();
        shown.truncate(40);
        // What is left of the PC, shown only when nothing is filtered out.
        let free = if !self.filter.is_empty() {
            0.0
        } else if by_cpu {
            (100.0 - self.reading.cpu).max(0.0)
        } else {
            self.reading.ram_total.saturating_sub(self.reading.ram) as f32
        };
        let amount = |v: f32| {
            if by_cpu {
                super::widgets::regional(format!("{v:.1}% CPU"))
            } else {
                gigabytes(v as u64)
            }
        };
        let mut blocks: Vec<(f32, String, Option<&PcApp>)> = shown
            .iter()
            .map(|a| (size(a), a.name.clone(), Some(*a)))
            .collect();
        if rest > 0.0 {
            blocks.push((rest, "Other".to_owned(), None));
        }
        if free > 0.0 {
            let name = if by_cpu { "Idle" } else { "Free" };
            blocks.push((free, name.to_owned(), None));
        }
        blocks.sort_by(|a, b| b.0.total_cmp(&a.0));
        let sizes: Vec<f32> = blocks.iter().map(|b| b.0).collect();
        // Laid out in a box of this shape, then stretched to the space there is.
        let (width, height) = (1600.0, 800.0);
        let boxes = conn_core::treemap::layout(&sizes, width, height)
            .into_iter()
            .map(|tile| {
                let (value, name, app) = &blocks[tile.index];
                let roomy = tile.w > 120.0 && tile.h > 60.0;
                let shade = match app {
                    Some(app) => 0.10 + (app.cpu / 40.0).min(1.0) * 0.45,
                    None => 0.0,
                };
                let detail = match app {
                    Some(app) if by_cpu => gigabytes(app.ram),
                    Some(app) => super::widgets::regional(format!("{:.1}% CPU", app.cpu)),
                    None => String::new(),
                };
                let picked = app.map(|app| Picked {
                    key: app.key.clone(),
                    pid: None,
                });
                div()
                    .id(("box", tile.index + usize::from(by_cpu) * 100))
                    .absolute()
                    .left(relative(tile.x / width))
                    .top(relative(tile.y / height))
                    .w(relative(tile.w / width))
                    .h(relative(tile.h / height))
                    .p(px(1.))
                    .child(
                        div()
                            .flex_rtl()
                            .flex_col()
                            .size_full()
                            .overflow_hidden()
                            .p(px(6.))
                            .rounded(px(8.))
                            .bg(Theme::alpha(t.acc, shade))
                            .when(app.is_none(), |el| el.border_1().border_color(t.line))
                            .when(roomy, |el| {
                                el.child(strong(name.clone(), 12.5, t.t1).truncate())
                                    .child(text(amount(*value), 11.5, t.t2))
                                    .child(text(detail, 11.5, t.t3))
                            }),
                    )
                    .when_some(picked, |el, picked| {
                        el.cursor_pointer()
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.picked = Some(picked.clone());
                                cx.notify();
                            }))
                    })
            });
        div()
            .flex_rtl()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(6.))
            .child(text(
                if by_cpu {
                    "Area is processor use, colour is how busy."
                } else {
                    "Area is memory, colour is processor use."
                },
                12.,
                t.t3,
            ))
            .child(div().relative().flex_1().min_h_0().children(boxes))
    }

    fn width_of(&self, label: &str) -> Option<f32> {
        self.settings.widths.split('|').find_map(|entry| {
            let (name, width) = entry.split_once(':')?;
            let width: f32 = width.parse().ok()?;
            (name == label).then_some(width.clamp(WIDTHS.0, WIDTHS.1))
        })
    }

    /// Move the column at `at` or change its width.
    fn arrange(&mut self, mut shown: Vec<String>, at: usize, what: Arrange, width: f32) {
        let Some(label) = shown.get(at).cloned() else {
            return;
        };
        match what {
            Arrange::Earlier if at > 0 => shown.swap(at, at - 1),
            Arrange::Later if at + 1 < shown.len() => shown.swap(at, at + 1),
            Arrange::Earlier | Arrange::Later => {}
            Arrange::Narrower | Arrange::Wider => {
                let step = if what == Arrange::Wider { 24.0 } else { -24.0 };
                let width = (width + step).clamp(WIDTHS.0, WIDTHS.1);
                let mut widths: Vec<String> = self
                    .settings
                    .widths
                    .split('|')
                    .filter(|e| !e.is_empty() && e.split(':').next() != Some(&label))
                    .map(str::to_owned)
                    .collect();
                widths.push(format!("{label}:{width}"));
                self.settings.widths = widths.join("|");
            }
        }
        self.settings.columns = shown.join(",");
        self.store_settings();
    }

    /// Save the list as it stands to the user's Documents folder.
    fn export(&mut self) {
        let mut out = String::from(
            "Name,PID,User,CPU %,GPU %,Memory bytes,Disk bytes per second,Path,Command line\r\n",
        );
        let field = csv;
        let (apps, info) = self.source();
        for app in apps {
            for proc in &app.procs {
                let row = self.process_line(app, proc, info);
                out += &format!(
                    "{},{},{},{:.1},{},{},{},{},{}\r\n",
                    field(&row.name),
                    proc.pid,
                    field(&row.info.user),
                    proc.cpu,
                    proc.gpu.map_or_else(String::new, |g| format!("{g:.1}")),
                    proc.ram,
                    proc.disk,
                    field(&row.info.path),
                    field(&row.info.command),
                );
            }
        }
        self.save_document("conn-processes.csv", &out);
    }

    /// Write a file into the user's Documents folder and say where it went.
    pub(super) fn save_document(&mut self, name: &str, words: &str) {
        let Some(folder) = documents() else {
            self.notice = Some("No Documents folder to save to.".to_owned());
            return;
        };
        let file = folder.join(name);
        if self.demo {
            self.notice = Some(format!("Would save the list to {}", file.display()));
            return;
        }
        let saved = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, words));
        self.notice = Some(match saved {
            Ok(()) => format!("Saved to {}", file.display()),
            Err(e) => format!("The file could not be saved: {e}"),
        });
    }
}

/// One CSV field. A spreadsheet must not read a name as a formula.
pub(super) fn csv(value: &str) -> String {
    let safe = if value.starts_with(['=', '+', '-', '@']) {
        format!("'{value}")
    } else {
        value.to_owned()
    };
    format!("\"{}\"", safe.replace('"', "\"\""))
}

/// The user's Documents folder.
pub(super) fn documents() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(std::path::PathBuf::from(base).join("Documents"))
}

/// Which strip is open under the toolbar.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Panel {
    #[default]
    None,
    Columns,
    Tools,
}

impl Panel {
    fn toggle(self, other: Panel) -> Panel {
        if self == other { Panel::None } else { other }
    }
}

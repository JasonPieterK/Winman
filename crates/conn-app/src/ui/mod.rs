//! The window: what it remembers, what you can ask, and the frame around pages.

mod check;
mod controls;
mod history;
mod keep;
mod lang;
pub(crate) use lang::tr;
mod live;
mod mini;
mod network;
mod overview;
mod perf;
mod processes;
mod safety;
mod services;
mod settings;
mod startup;
mod strip;
mod table;
mod theme;
mod typing;
mod widgets;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use widgets::Mirror as _;
use widgets::Press as _;

use conn_core::history::Record;
use conn_core::limits::REALTIME;
use conn_core::netuse::Traffic;
use conn_core::power::{CardClock, CardPower, Plan as PowerPlan};
use conn_core::procs::Info;
use conn_core::saved::{self, Saved, Settings};
use conn_core::services::{Action, Service};
use conn_core::startup::{Item, Place};
use conn_core::thermal::Sensor;
use conn_core::update::{Release, SOURCE, changelog, newer};
use conn_core::{App as PcApp, Connection, Kind, Limits, Machine, Reading};
use futures::StreamExt;
use gpui::{
    AnimationExt as _, AnyElement, App, Bounds, Context, FocusHandle, FontWeight, KeyDownEvent,
    RenderImage, SharedString, TitlebarOptions, Window, WindowBounds, WindowControlArea,
    WindowOptions, div, img, prelude::*, px, size,
};

use self::theme::Theme;
use self::widgets::{Look, button, card, icon, strong, text, tile};
use crate::Options;
use crate::assets::{Assets, FONTS};
use crate::updater;
use crate::worker::{self, Command, Event, Tool, Tray, Watch};

/// The key under which all other apps share limits. Matches the engine.
pub const OTHERS: &str = "*others";
const HISTORY: usize = 60;
/// How often the graphs are redrawn while the window is in front. A graph
/// moves less than a pixel in this time, so drawing more often only costs.
const FRAME: Duration = Duration::from_millis(66);
const KEEP_FOR: Duration = Duration::from_secs(15);
/// The official releases of the sensor driver.
const DRIVER_PAGE: &str = "https://github.com/namazso/PawnIO.Setup/releases";

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Overview,
    Controls,
    Processes,
    Safety,
    Performance,
    Services,
    Startup,
    Network,
    History,
    Settings,
}

impl Page {
    /// In the order shown, grouped: control, watch, manage, settings.
    const ALL: [Page; 10] = [
        Page::Overview,
        Page::Controls,
        Page::Safety,
        Page::Processes,
        Page::Performance,
        Page::History,
        Page::Services,
        Page::Startup,
        Page::Network,
        Page::Settings,
    ];

    /// The places in `ALL` where a new group starts.
    const GROUPS: [usize; 3] = [3, 6, 9];

    fn watch(self) -> Watch {
        match self {
            Page::Processes => Watch::Processes,
            Page::Performance => Watch::Machine,
            Page::Services => Watch::Services,
            Page::Startup => Watch::Startup,
            Page::Network => Watch::Network,
            _ => Watch::Nothing,
        }
    }

    /// The rail has room for a short word only.
    fn short(self) -> &'static str {
        match self {
            Page::Performance => "Perf.",
            _ => self.name(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Page::Overview => "Overview",
            Page::Controls => "Controls",
            Page::Processes => "Processes",
            Page::Safety => "Safety",
            Page::Performance => "Performance",
            Page::Services => "Services",
            Page::Startup => "Startup",
            Page::Network => "Network",
            Page::History => "History",
            Page::Settings => "Settings",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Page::Overview => "overview",
            Page::Controls => "controls",
            Page::Processes => "processes",
            Page::Safety => "shield",
            Page::Performance => "perf",
            Page::Services => "services",
            Page::Startup => "startup",
            Page::Network => "net",
            Page::History => "history",
            Page::Settings => "gear",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Metric {
    Cpu,
    Gpu,
    Ram,
    Vram,
    Disk,
    Net,
}

impl Metric {
    pub const ALL: [Metric; 6] = [
        Metric::Cpu,
        Metric::Gpu,
        Metric::Ram,
        Metric::Vram,
        Metric::Disk,
        Metric::Net,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Metric::Cpu => "CPU",
            Metric::Gpu => "GPU",
            Metric::Ram => "RAM",
            Metric::Vram => "GPU memory",
            Metric::Disk => "Disk",
            Metric::Net => "Network",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Metric::Cpu => "cpu",
            Metric::Gpu => "gpu",
            Metric::Ram => "ram",
            Metric::Vram => "vram",
            Metric::Disk => "disk",
            Metric::Net => "net",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Lever {
    Cpu,
    RamLoaded,
    RamTotal,
    Frames,
    Upload,
    /// Most of the graphics card the app may use.
    Gpu,
    RamKeep,
    CardPower,
    CardClock,
}

/// A small list that floats by the thing that opened it.
#[derive(Clone, PartialEq, Eq)]
pub enum Menu {
    Pick(&'static str),
    Device(String),
}

/// One second of history. Shares are of the whole PC, 0..1.
#[derive(Clone, Copy, Default)]
pub struct Point {
    /// Per metric: chosen apps, other apps, Windows.
    pub split: [[f32; 3]; 6],
    /// Per metric: the total in its own unit.
    pub total: [f64; 6],
}

/// Which setting a typed line goes to.
#[derive(Clone, PartialEq, Eq)]
pub enum Words {
    /// The days the history graphs should show.
    HistoryDates,
    HistoryFolder,
    /// A new name for a part on the Performance page, by its key.
    DeviceName(String),
    HideRules,
    FileManager,
}

enum Dialog {
    Change {
        key: String,
        limits: Limits,
    },
    GiveAll {
        key: String,
    },
    Close {
        key: String,
    },
    Service {
        name: String,
        action: Action,
    },
    DeleteStartup {
        place: Place,
        name: String,
        title: String,
    },
    GameCheck {
        key: String,
    },
    FpsCheck {
        key: String,
    },
    IgnoreAntiCheat {
        key: String,
    },
    Cut(Connection),
    GetDriver,
    GuardOff,
    /// A list or a path the user types.
    Words(Words),
    /// Waiting for the new key combination.
    Hotkey,
    End {
        pids: Vec<u32>,
        name: String,
    },
    Dump {
        pid: u32,
        name: String,
    },
    RestartExplorer,
    /// Take out everything Conn put into Windows.
    RemoveParts,
    /// Ask the other programs on the graphics card to close.
    CloseGpu(Vec<(String, Vec<u32>)>),
    Run {
        /// 0 ordinary, 1 administrator, 2 SYSTEM, 3 TrustedInstaller.
        who: u8,
        /// Every privilege switched on, for the last two.
        all: bool,
    },
    FindLock,
    RunOther,
    ClearHistory,
    SelfTest,
    Note {
        key: String,
    },
    SignOut {
        session: u32,
        user: String,
    },
    /// A list to read.
    Found {
        title: String,
        lines: Vec<String>,
    },
}

type Plan = (BTreeMap<String, Limits>, Vec<String>);

pub struct Conn {
    pub theme: Theme,
    commands: Sender<Command>,
    pub demo: bool,
    pub elevated: bool,
    pub cores: usize,
    pub gpu_name: Option<String>,
    pub npu_name: Option<String>,
    pub reading: Reading,
    pub apps: Vec<PcApp>,
    pub icons: HashMap<String, Arc<RenderImage>>,
    pub history: VecDeque<Point>,
    live: live::Frames,
    /// Per app, the controls Windows is blocking right now.
    pub blocked: BTreeMap<String, Vec<String>>,
    /// The window is in front and shows a graph, so it redraws all the time.
    gliding: bool,
    /// Per app: CPU %, GPU %, RAM bytes.
    pub app_history: HashMap<String, VecDeque<(f32, f32, u64)>>,
    /// Control changes and guard actions, by sample number.
    pub marks: Vec<(u64, String)>,
    pub samples: u64,
    pub wanted: BTreeMap<String, Limits>,
    pub chosen: Vec<String>,
    undo: Vec<Plan>,
    pub page: Page,
    pub metric: Metric,
    pub selected: String,
    pub expanded: BTreeSet<String>,
    pub filter: String,
    pub info: HashMap<u32, Info>,
    /// The list as it was when paused.
    frozen: Option<(Vec<PcApp>, HashMap<u32, Info>)>,
    /// Paused only while Ctrl is held.
    holding: bool,
    picked: Option<processes::Picked>,
    /// Closed branches of the process tree.
    closed: BTreeSet<u32>,
    panel: processes::Panel,
    suspended: BTreeSet<u32>,
    /// What is typed into an open dialog.
    input: String,
    dialog: Option<Dialog>,
    keep: Option<(Instant, Plan)>,
    pub drag: Option<(Lever, f32)>,
    /// Newest first: when and what.
    pub log: Vec<(Instant, String)>,
    notice: Option<String>,
    accepted: bool,
    ticked: bool,
    pub machine: Machine,
    pub device: perf::Device,
    /// Bytes per second for each disk and adapter.
    pub device_lines: HashMap<String, VecDeque<f32>>,
    /// Apps whose handles or processes keep growing.
    handle_trend: conn_core::marks::Trend,
    child_trend: conn_core::marks::Trend,
    growing_handles: std::collections::HashSet<String>,
    growing_children: std::collections::HashSet<String>,
    /// When each app last had a window, in seconds.
    windowed: HashMap<String, u64>,
    /// The neural processor's last minute.
    pub npu_line: VecDeque<f32>,
    /// A minute of each kind of graphics engine.
    pub engine_lines: std::collections::BTreeMap<String, VecDeque<f32>>,
    /// Which threads are drawn: 0 all, 1 performance, 2 efficiency.
    pub core_kind: usize,
    pub thread_lines: Vec<VecDeque<f32>>,
    pub services: Vec<Service>,
    pub services_error: Option<String>,
    /// The picked service's short name.
    pub service: String,
    pub startup: Vec<Item>,
    pub connections: Vec<Connection>,
    /// Per app, bytes in the last second.
    pub net_use: HashMap<String, Traffic>,
    /// Why there are no per app network numbers, if there are none.
    pub net_note: Option<String>,
    /// The background service: not installed, or whether it runs.
    pub helper: Option<bool>,
    group_network: bool,
    /// All, TCP, UDP, waiting or connected.
    connection_filter: usize,
    service_filter: usize,
    /// History, oldest first.
    pub records: Vec<Record>,
    pub range: usize,
    /// Seconds the history graphs cover.
    span: u64,
    /// What happened, oldest first.
    pub notes: Vec<conn_core::history::Note>,
    /// The history graphs that are switched off, one bit each.
    lanes_off: u8,
    /// All the chosen readings in one graph.
    overlay: bool,
    /// Where the pointer was last, while the graphs are dragged.
    history_drag: Option<f32>,
    /// The graph, slice and height (of 1000) under the pointer on History.
    hover: Option<(usize, usize, u32)>,
    history_options: bool,
    menu: Option<Menu>,
    cores_open: bool,
    /// Where the device list's edge was taken hold of, and its width then.
    width_drag: Option<(f32, f32)>,
    /// Where the Services list is scrolled to.
    service_scroll: gpui::UniformListScrollHandle,
    /// The history's side panel lists the whole range, not one moment.
    range_view: bool,
    /// Above the critical level now.
    critical: bool,
    /// Where the running block of the icon is.
    #[cfg_attr(not(windows), allow(dead_code))]
    runner: usize,
    /// The window's backdrop has to be set again.
    pub backdrop_changed: bool,
    /// The window is see-through and Windows blurs what is behind it.
    frosted: bool,
    /// Seconds the history graphs are stepped back from now.
    back: u64,
    heat: bool,
    /// The column of the history that was clicked.
    pub moment: Option<usize>,
    pub settings: Settings,
    /// Values saved per app, and the ones already put on since Conn started.
    pub saved: BTreeMap<String, Saved>,
    pub applied: BTreeSet<String>,
    /// The hang guard has let go since Conn started.
    guard_let_go: bool,
    /// Nothing of the main window can be seen, so it is not drawn again.
    unseen: bool,
    pub plans: Vec<PowerPlan>,
    pub active_plan: Option<u128>,
    pub card_power: Option<CardPower>,
    pub card_clock: Option<CardClock>,
    /// Games with anti-cheat you chose to change anyway, until Conn closes.
    pub allowed: BTreeSet<String>,
    pub cpu_ceiling: Option<u32>,
    /// Hardware that seldom changes, read when Performance is opened.
    pub facts: conn_core::detail::Facts,
    /// Rows picked together with Ctrl+click.
    marked: Vec<processes::Picked>,
    /// The order of the list while the pointer is over it.
    held: Option<std::collections::HashMap<(String, Option<u32>), usize>>,
    trend: conn_core::marks::Trend,
    /// The program whose share the history's processor graph shows.
    follow: Option<String>,
    /// The lines of a self test that is running.
    testing: Option<Vec<String>>,
    /// Per app, whether its graphics limits took.
    gpu_status: std::collections::BTreeMap<String, Vec<(bool, String)>>,
    /// Apps whose memory has grown steadily.
    growing: std::collections::HashSet<String>,
    /// Graphics cards in this PC, and the card chosen per program path.
    pub cards: usize,
    pub card_choices: HashMap<String, usize>,
    pub at_sign_in: bool,
    pub sensor: Sensor,
    pub update: updater::State,
    /// The update banner was put off until the next start or check.
    update_later: bool,
    pub installed: bool,
    /// Whether Task Manager's shortcuts open Conn.
    pub replaces_taskmgr: bool,
    mini: Option<gpui::WindowHandle<mini::Mini>>,
    strips: Vec<gpui::WindowHandle<strip::Strip>>,
    /// Seconds between readings, as last asked for.
    #[cfg_attr(not(windows), allow(dead_code))]
    pace: u32,
    /// The taskbar monitor's look changed and its windows must be reopened.
    pub strips_changed: bool,
    alerts: conn_core::alerts::Watcher,
    /// Where the window is now, to be remembered.
    bounds_now: Option<String>,
    check: Option<check::Check>,
    check_report: Option<check::Report>,
    tween_from: Instant,
    focus: FocusHandle,
    /// Holds the keys inside the dialog that is open.
    dialog_focus: FocusHandle,
    /// Where the text an input method is composing starts, in bytes.
    composing: Option<usize>,
    /// Earlier searches, for Ctrl+Z.
    filter_past: Vec<String>,
}

fn accepted_file() -> std::path::PathBuf {
    conn_core::journal::data_dir().join("accepted")
}

impl Conn {
    /// The change log's lines for this version, once after an update.
    fn whats_new(&mut self) {
        let now = env!("CARGO_PKG_VERSION");
        if self.demo || self.settings.seen_version == now {
            return;
        }
        // No version seen but an earlier start: an update from before this.
        let updated = if self.settings.seen_version.is_empty() {
            self.settings.since != 0
        } else {
            newer(&self.settings.seen_version, now)
        };
        let lines = changelog(include_str!("../../../../CHANGELOG.md"), now);
        if updated && !lines.is_empty() {
            self.dialog = Some(Dialog::Found {
                title: tr("What's new".into()).to_string(),
                lines,
            });
        }
        now.clone_into(&mut self.settings.seen_version);
        self.store_settings();
    }

    fn check_updates(&mut self) {
        if SOURCE.configured() && !self.update.busy() {
            self.update = updater::State::Checking;
            self.update_later = false;
            self.send(Command::CheckUpdate {
                beta: self.settings.beta,
            });
        }
    }

    fn install_update(&mut self, release: Release) {
        self.update = updater::State::Downloading(release.clone(), 0);
        self.update_later = false;
        self.send(Command::InstallUpdate(release));
    }

    /// The update banner: what is new, how far it is, or why it failed.
    fn update_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let busy = self.update.busy();
        let (release, action) = match &self.update {
            updater::State::Available(r) if r.version != self.settings.skipped => {
                (Some(r), "Update now")
            }
            updater::State::Failed(_, Some(r)) => (Some(r), "Try again"),
            _ => (None, ""),
        };
        if !busy && (release.is_none() || self.update_later) {
            return None;
        }
        // The notes have their place in Settings; one line here.
        let words = match &self.update {
            updater::State::Available(r) => {
                format!("{} {}", tr("New version".into()), r.version)
            }
            state => state.words(),
        };
        let mut body = div()
            .flex_rtl()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(52.))
            .px(px(18.))
            .rounded(px(18.))
            .border_1()
            .border_color(t.acc)
            .bg(t.badbg)
            .child(icon("download", 18., t.acct))
            .child(text(words, 13.5, t.t1).flex_1().min_w_0().truncate());
        if let updater::State::Downloading(_, percent) = self.update {
            body = body.child(
                div()
                    .w(px(160.))
                    .h(px(6.))
                    .rounded(px(3.))
                    .bg(t.well)
                    .child(
                        div()
                            .w(px(f32::from(percent) * 1.6))
                            .h_full()
                            .rounded(px(3.))
                            .bg(t.acc),
                    ),
            );
        }
        if let Some(release) = release.cloned() {
            body = body
                .child(
                    button(&t, "banner-update", "download", action, Look::Main)
                        .h(px(34.))
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.install_update(release.clone());
                            cx.notify();
                        })),
                )
                .child(
                    button(&t, "banner-later", "x", "Later", Look::Quiet)
                        .h(px(34.))
                        .on_press(cx.listener(|this, _, _, cx| {
                            this.update_later = true;
                            cx.notify();
                        })),
                );
        }
        Some(body.into_any_element())
    }

    /// One gentle request, a week after Conn was first opened, and never again.
    fn ask_for_a_star(&mut self) {
        if self.demo || self.settings.star_asked {
            return;
        }
        let today = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() / 86_400);
        if self.settings.since == 0 {
            self.settings.since = today;
            self.store_settings();
        } else if today >= self.settings.since + 7 && self.notice.is_none() {
            self.notice = Some(
                "If Conn helps you, a star on its project page helps others find it. \
                 The link is in Settings, under About."
                    .to_owned(),
            );
            self.settings.star_asked = true;
            self.store_settings();
        }
    }

    fn new(options: &Options, commands: Sender<Command>, cx: &mut Context<Self>) -> Self {
        // Sample mode starts from nothing and writes nothing.
        let read = |path| {
            if options.demo {
                String::new()
            } else {
                std::fs::read_to_string(path).unwrap_or_default()
            }
        };
        let settings = Settings::from_text(&read(saved::settings_file()));
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let stored = saved::apps_from_text(&read(saved::apps_file()), cores);
        let theme = if options.light || settings.light {
            theme::light()
        } else {
            theme::dark()
        };
        let wanted = if settings.reopen_page {
            &settings.last_page
        } else {
            &settings.start_page
        };
        let page =
            Self::first_page(options.page.as_deref().unwrap_or(wanted)).unwrap_or(Page::Overview);
        let show = options.show.as_deref();
        let accepted = show != Some("firstrun")
            && (options.demo || options.shot.is_some() || accepted_file().exists());
        #[cfg(windows)]
        let elevated = conn_power::process::is_elevated();
        #[cfg(not(windows))]
        let elevated = true;
        let mut this = Self {
            theme,
            commands,
            demo: options.demo,
            elevated,
            cores,
            gpu_name: None,
            npu_name: None,
            reading: Reading::default(),
            apps: Vec::new(),
            icons: HashMap::new(),
            history: VecDeque::new(),
            live: VecDeque::new(),
            blocked: BTreeMap::new(),
            gliding: false,
            app_history: HashMap::new(),
            marks: Vec::new(),
            samples: 0,
            wanted: BTreeMap::new(),
            chosen: Vec::new(),
            undo: Vec::new(),
            page,
            metric: Metric::Cpu,
            selected: String::new(),
            expanded: BTreeSet::new(),
            filter: String::new(),
            info: HashMap::new(),
            frozen: None,
            holding: false,
            picked: None,
            closed: BTreeSet::new(),
            panel: processes::Panel::None,
            suspended: BTreeSet::new(),
            input: String::new(),
            dialog: None,
            keep: None,
            drag: None,
            log: Vec::new(),
            notice: None,
            accepted,
            ticked: false,
            machine: Machine::default(),
            device: perf::Device::Cpu,
            device_lines: HashMap::new(),
            handle_trend: conn_core::marks::Trend::counting(1000),
            child_trend: conn_core::marks::Trend::counting(10),
            growing_handles: Default::default(),
            growing_children: Default::default(),
            windowed: HashMap::new(),
            npu_line: VecDeque::new(),
            engine_lines: Default::default(),
            core_kind: 0,
            thread_lines: Vec::new(),
            services: Vec::new(),
            services_error: None,
            service: String::new(),
            startup: Vec::new(),
            connections: Vec::new(),
            net_use: HashMap::new(),
            net_note: None,
            helper: None,
            group_network: false,
            connection_filter: 0,
            service_filter: 0,
            records: Vec::new(),
            range: 0,
            span: history::RANGES[0].1,
            notes: Vec::new(),
            lanes_off: 0,
            overlay: false,
            history_drag: None,
            hover: None,
            history_options: false,
            menu: None,
            cores_open: false,
            width_drag: None,
            service_scroll: gpui::UniformListScrollHandle::new(),
            range_view: false,
            critical: false,
            runner: 0,
            backdrop_changed: true,
            frosted: false,
            back: 0,
            heat: false,
            moment: None,
            settings,
            saved: stored,
            applied: BTreeSet::new(),
            guard_let_go: false,
            unseen: false,
            plans: Vec::new(),
            active_plan: None,
            card_power: None,
            card_clock: None,
            allowed: BTreeSet::new(),
            cpu_ceiling: None,
            facts: conn_core::detail::Facts::default(),
            marked: Vec::new(),
            held: None,
            trend: conn_core::marks::Trend::default(),
            follow: None,
            testing: None,
            gpu_status: std::collections::BTreeMap::new(),
            growing: std::collections::HashSet::new(),
            cards: 0,
            card_choices: HashMap::new(),
            #[cfg(windows)]
            at_sign_in: !options.demo && crate::install::starts_at_sign_in(),
            #[cfg(not(windows))]
            at_sign_in: false,
            #[cfg(windows)]
            installed: !options.demo && crate::install::installed().is_some(),
            #[cfg(not(windows))]
            installed: false,
            #[cfg(windows)]
            replaces_taskmgr: !options.demo && crate::taskmgr::is_on(),
            #[cfg(not(windows))]
            replaces_taskmgr: false,
            mini: None,
            strips: Vec::new(),
            pace: 0,
            strips_changed: false,
            alerts: Default::default(),
            bounds_now: None,
            sensor: Sensor::Off,
            update: updater::State::Idle,
            update_later: false,
            check: None,
            check_report: None,
            tween_from: Instant::now(),
            focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            composing: None,
            filter_past: Vec::new(),
        };
        if options.demo {
            this.cores = 12;
            this.selected = "hd-player.exe".to_owned();
            this.wanted.insert(
                "hd-player.exe".to_owned(),
                Limits {
                    cpu: 20,
                    priority: 0,
                    ..Limits::default()
                },
            );
            this.chosen
                .push("fortniteclient-win64-shipping.exe".to_owned());
            // For screenshots in another language: `--show lang:id`.
            if let Some(code) = show.and_then(|s| s.strip_prefix("lang:")) {
                this.settings.language = code.to_owned();
                this.apply_language();
            }
            // For screenshots of the taskbar monitor: `--show strip:Graphs`.
            if let Some(style) = show.and_then(|s| s.strip_prefix("strip:")) {
                this.settings.strip = style.to_owned();
            }
            // For screenshots of the frames check's result: `--show fps`.
            if show == Some("fps") {
                let fps = |average, low| Some(conn_core::frames::Fps { average, low });
                this.check_report = Some(check::Report::Frames {
                    name: "Fortnite".to_owned(),
                    off: fps(96.0, 58.0),
                    on: fps(118.0, 84.0),
                });
            }
            if show == Some("giveall") {
                this.dialog = Some(Dialog::GiveAll {
                    key: "fortniteclient-win64-shipping.exe".to_owned(),
                });
            }
        }

        #[cfg(windows)]
        widgets::set_comma(crate::sys::decimal_comma());
        widgets::set_units(this.settings.decimal, this.settings.bits, this.settings.iec);
        widgets::set_text_size(this.settings.text_size);
        theme::set_motion(!this.settings.no_motion);
        this.apply_language();
        this.apply_warnings();
        this.send(Command::Rate(this.settings.every.max(1)));
        #[cfg(windows)]
        if !this.demo && this.settings.hotkey {
            crate::tray::hotkey(true, &this.settings.hotkey_key);
        }
        this.send(Command::Watch(this.page.watch()));
        this.send(Command::ReadFacts);
        this.send(Command::Helper(None));
        if this.settings.cpu_sets {
            this.send(Command::CpuSets(true));
        }
        if this.settings.guard_off {
            this.send(Command::Guard(false));
        }
        if this.settings.guard_end {
            this.send(Command::GuardEnds(true));
        }
        if !this.demo && !this.settings.no_update_check {
            this.check_updates();
        }
        if this.settings.cpu_sensor {
            this.send(Command::CpuSensor(true));
        }

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                let redraw = this.update(cx, |this, cx| {
                    if this.gliding && !this.unseen {
                        cx.notify();
                    }
                });
                if redraw.is_err() {
                    break;
                }
            }
        })
        .detach();

        if !this.settings.strip.is_empty() {
            this.apply_strips(cx);
        }
        if options.shot.is_none() {
            this.whats_new();
        }
        this.ask_for_a_star();

        // Tell the guard the window still answers, and run the undo countdown.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        this
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        self.send(Command::Heartbeat);
        self.look(cx);
        if let Some(bounds) = self.bounds_now.take()
            && bounds != self.settings.bounds
        {
            self.settings.bounds = bounds;
            self.store_settings();
        }
        if self.check.is_some() {
            self.run_check();
            self.redraw(cx);
        }
        if let Some((until, _)) = &self.keep {
            if Instant::now() >= *until {
                self.revert();
                self.note("Not kept in 15 seconds, so it went back.");
            }
            cx.notify();
        }
    }

    /// See whether the main window can be seen at all.
    fn look(&mut self, cx: &mut Context<Self>) {
        #[cfg(windows)]
        let unseen = crate::sys::unseen();
        #[cfg(not(windows))]
        let unseen = false;
        let small = self.mini.is_some_and(|w| w.is_active(cx).is_some());
        crate::worker::few_pulses(unseen && !small && self.strips.is_empty());
        if std::mem::replace(&mut self.unseen, unseen) && !unseen {
            cx.notify();
        }
    }

    /// Draw again what can be seen. A window behind a game, or put away, is
    /// left as it is; the small windows still move.
    fn redraw(&self, cx: &mut Context<Self>) {
        if !self.unseen {
            cx.notify();
            return;
        }
        for strip in &self.strips {
            let _ = strip.update(cx, |_, _, cx| cx.notify());
        }
        if let Some(mini) = self.mini {
            let _ = mini.update(cx, |_, _, cx| cx.notify());
        }
    }

    fn send(&self, command: Command) {
        // The worker only stops when the window does.
        let _ = self.commands.send(command);
    }

    fn take(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Pointed(pid) => {
                let found = self
                    .apps
                    .iter()
                    .find(|a| a.procs.iter().any(|p| p.pid == pid))
                    .map(|a| a.key.clone());
                if let Some(key) = found {
                    self.notice = Some(format!("That window belongs to {}.", self.name_of(&key)));
                    self.expanded.insert(key.clone());
                    self.marked.clear();
                    self.picked = Some(processes::Picked {
                        key,
                        pid: Some(pid),
                    });
                }
            }
            Event::Details(info) => {
                self.info = info;
                self.watch_leaks();
            }
            Event::Suspended(pids) => self.suspended = pids.into_iter().collect(),
            Event::Found { title, lines } => self.dialog = Some(Dialog::Found { title, lines }),
            Event::CardPower(card) => self.card_power = card,
            Event::CardClock(clock) => self.card_clock = clock,
            Event::CpuCeiling(percent) => self.cpu_ceiling = percent,
            Event::GpuStatus(status) => self.gpu_status = status,
            Event::SelfTest(line) => {
                self.notice = Some(line.clone());
                self.testing.get_or_insert_default().push(line);
            }
            Event::SelfTestDone => {
                let lines = self
                    .testing
                    .take()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|l| !l.starts_with("..."))
                    .collect();
                self.notice = None;
                self.dialog = Some(Dialog::Found {
                    title: "Self test".to_owned(),
                    lines,
                });
            }
            Event::Facts(facts) => self.facts = *facts,
            Event::GpuChoices { cards, choices } => {
                self.cards = cards;
                self.card_choices = choices;
            }
            Event::Plans(plans, active) => {
                self.plans = plans;
                self.active_plan = active;
            }
            Event::Tray(Tray::Open) => {
                if self.settings.tray_panel {
                    self.open_panel(cx);
                } else {
                    #[cfg(windows)]
                    crate::sys::show_window();
                }
            }
            Event::Tray(Tray::Toggle) => {
                #[cfg(windows)]
                crate::sys::toggle_window();
            }
            Event::Tray(Tray::Monitor) => self.open_mini(cx),
            Event::Tray(Tray::AllOff) => self.all_off(),
            Event::Tray(Tray::Quit) => cx.quit(),
            Event::Sensor(sensor) => self.sensor = sensor,
            Event::Update(state) => {
                // Windows' own notice, for when the window is hidden. The
                // banner says the rest.
                #[cfg(windows)]
                if let updater::State::Available(release) = &state
                    && release.version != self.settings.skipped
                    && !self.demo
                {
                    crate::tray::notify(&format!(
                        "Conn {} is ready. Install it from Conn.",
                        release.version
                    ));
                }
                let restart = state == updater::State::Restart;
                self.update = state;
                if restart {
                    cx.quit();
                }
            }
            Event::Sample { reading, apps } => self.sample(reading, apps),
            Event::Pulse { pulse, at } => self.take_pulse(pulse, at),
            Event::Icons(icons) => self.icons.extend(icons),
            Event::Refused(list) => {
                if let Some(first) = list.first() {
                    let more = match list.len() {
                        1 => String::new(),
                        n => format!(" (and {} more)", n - 1),
                    };
                    self.notice = Some(format!("{first}{more}"));
                    for line in list {
                        if self.log.first().is_none_or(|(_, l)| *l != line) {
                            self.note(&line);
                        }
                    }
                }
            }
            Event::Blocked(blocked) => {
                for (key, lines) in &blocked {
                    for line in lines {
                        if !self.blocked.get(key).is_some_and(|l| l.contains(line)) {
                            let name = self.app(key).map_or(key.as_str(), |a| &a.name);
                            let line = format!("{name}: {line}");
                            self.note(&line);
                        }
                    }
                }
                self.blocked = blocked;
            }
            Event::Cleared(why) => {
                self.guard_let_go = true;
                self.allowed.clear();
                self.send(Command::Allow(BTreeSet::new()));
                // A running check would put the limits back.
                self.drop_check();
                self.wanted.clear();
                self.chosen.clear();
                self.keep = None;
                self.dialog = None;
                let text = format!("Hang guard let go. {why}");
                self.marks
                    .push((self.samples, "Hang guard let go".to_owned()));
                self.note(&text);
                self.notice = Some(text);
            }
            Event::Notice(text) => {
                self.note(&text);
                self.notice = Some(text);
            }
            Event::Gpu(name) => self.gpu_name = name,
            Event::Npu(name) => self.npu_name = name,
            Event::Machine(machine) => self.take_machine(machine),
            Event::Services(Ok(list)) => {
                self.services_error = None;
                self.services = list;
            }
            Event::Services(Err(e)) => self.services_error = Some(e),
            Event::Startup(list) => self.startup = list,
            Event::Connections(list) => self.connections = list,
            Event::Helper(state, problem) => {
                self.helper = state;
                if let Some(problem) = problem {
                    self.note(&format!("Background service: {problem}"));
                    self.notice = Some(problem);
                }
            }
            Event::NetUse(Ok(by_app)) => {
                self.net_note = None;
                self.net_use = by_app;
            }
            Event::NetUse(Err(note)) => {
                self.net_note = Some(note);
                self.net_use.clear();
            }
            Event::History(records) => self.records = records,
            Event::Notes(notes) => self.notes = notes,
            Event::Note(note) => self.notes.push(note),
            Event::Record(record) => {
                let time = record.time;
                self.records.push(record);
                // About once an hour, merge what has grown old.
                if self.records.len().is_multiple_of(720) {
                    let records = std::mem::take(&mut self.records);
                    let keep = conn_core::history::keep_for(self.settings.history_days);
                    self.records = conn_core::history::thin(records, time, keep);
                }
            }
        }
    }

    fn sample(&mut self, reading: Reading, apps: Vec<PcApp>) {
        let mut point = Point::default();
        let ram_total = reading.ram_total.max(1) as f32;
        for app in &apps {
            let who = if self.chosen.contains(&app.key) {
                0
            } else if app.kind == Kind::Windows {
                2
            } else {
                1
            };
            point.split[Metric::Cpu as usize][who] += app.cpu / 100.0;
            point.split[Metric::Gpu as usize][who] += app.gpu.unwrap_or(0.0) / 100.0;
            point.split[Metric::Ram as usize][who] += app.ram as f32 / ram_total;
        }
        point.total = [
            f64::from(reading.cpu),
            f64::from(reading.gpu.unwrap_or(0.0)),
            reading.ram as f64,
            reading.vram.unwrap_or(0) as f64,
            reading.disk as f64,
            reading.net as f64,
        ];
        // Scale the per app shares so that they add up to what Windows reports.
        for metric in [Metric::Cpu, Metric::Gpu, Metric::Ram] {
            let m = metric as usize;
            let used = match metric {
                Metric::Ram => point.total[m] as f32 / ram_total,
                _ => point.total[m] as f32 / 100.0,
            };
            let sum: f32 = point.split[m].iter().sum();
            if sum > 0.0 {
                for share in &mut point.split[m] {
                    *share *= used / sum;
                }
            }
        }
        self.history.push_back(point);
        while self.history.len() > HISTORY {
            self.history.pop_front();
        }
        self.samples += 1;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.growing = self
            .trend
            .growing(now, apps.iter().map(|a| (a.key.as_str(), a.ram)));
        for app in &apps {
            let line = self.app_history.entry(app.key.clone()).or_default();
            line.push_back((app.cpu, app.gpu.unwrap_or(0.0), app.ram));
            while line.len() > 30 {
                line.pop_front();
            }
        }
        self.app_history
            .retain(|key, _| apps.iter().any(|a| a.key == *key));
        self.marks
            .retain(|(at, _)| self.samples - at < HISTORY as u64);
        self.reading = reading;
        self.apps = apps;
        self.watch_load();
        self.measure_check();
        if self.accepted {
            self.apply_saved();
        }
        if !self.apps.iter().any(|a| a.key == self.selected)
            && self.selected != OTHERS
            && let Some(app) = self.busiest()
        {
            self.selected = app.key.clone();
        }
        self.tween_from = Instant::now();
    }

    /// Keep the icon's words up to date and warn when the PC stays full.
    fn watch_load(&mut self) {
        #[cfg(windows)]
        if !self.demo {
            self.pace();
        }
        // A copy of the two figures, so the icon can be drawn meanwhile.
        let r = self.reading.clone();
        let memory = r.ram as f32 / r.ram_total.max(1) as f32 * 100.0;
        // A second limit, above the ordinary warning.
        let worst = r.cpu.max(memory);
        let limit = self.settings.warn_critical as f32;
        let was = self.critical;
        self.critical = limit > 0.0 && worst >= if was { limit - 5.0 } else { limit };
        #[cfg(windows)]
        if !self.demo {
            let busiest = self
                .apps
                .iter()
                .max_by(|a, b| a.cpu.total_cmp(&b.cpu))
                .map_or_else(String::new, |a| {
                    format!("\nMost CPU: {} {:.0}%", a.name, a.cpu)
                });
            let gpu = r.gpu.map_or_else(String::new, |g| format!("  GPU {g:.0}%"));
            crate::tray::status(&format!(
                "Conn\nCPU {:.0}%  RAM {memory:.0}%{gpu}{busiest}",
                r.cpu
            ));
            if self.critical && !was {
                crate::tray::notify(&format!(
                    "Critical: CPU {:.0}%, memory {memory:.0}%.",
                    r.cpu
                ));
            }
            let picture = self.tray_picture(memory);
            crate::tray::picture(picture);
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let warning = self.alerts.add(r.cpu, memory, now);
        if let Some(words) = warning.filter(|_| self.settings.alerts) {
            self.note(&words);
            #[cfg(windows)]
            if !self.demo {
                crate::tray::notify(&words);
            }
        }
    }

    /// The icon beside the clock, as the settings want it.
    #[cfg(windows)]
    fn tray_picture(&mut self, memory: f32) -> Option<Vec<u8>> {
        use conn_core::trayart;
        let colour = if self.critical {
            (255, 60, 40)
        } else {
            (255, 163, 61)
        };
        let cpu = self.reading.cpu;
        match self.settings.tray_look.as_str() {
            "CPU" => Some(trayart::number(cpu, colour)),
            "Memory" => Some(trayart::number(memory, colour)),
            "Graph" => {
                let past: Vec<f32> = self
                    .trace(Metric::Cpu)
                    .iter()
                    .rev()
                    .take(8)
                    .rev()
                    .map(|p| p.1 * 100.0)
                    .collect();
                Some(trayart::trend(&past, colour))
            }
            "Shares" => Some(trayart::shares(cpu, memory, colour)),
            "Runner" => {
                self.runner += 1 + (cpu / 20.0) as usize;
                Some(trayart::runner(self.runner, colour))
            }
            // Conn's own picture, unless something is critical.
            _ => self
                .critical
                .then(|| trayart::number(cpu.max(memory), colour)),
        }
    }

    pub fn open_panel(&mut self, cx: &mut Context<Self>) {
        let entity = cx.entity();
        cx.defer(move |cx| mini::open_panel(entity, cx));
    }

    /// Read less often while nobody can see the window, if the user chose so.
    #[cfg(windows)]
    fn pace(&mut self) {
        let s = &self.settings;
        let usual = s.every.max(1);
        let other = match crate::sys::window_state() {
            1 => s.every_min,
            2 => s.every_tray,
            _ => 0,
        };
        let now = if other == 0 { usual } else { other };
        if self.pace != now {
            self.pace = now;
            self.send(Command::Rate(now));
        }
    }

    pub fn open_mini(&mut self, cx: &mut Context<Self>) {
        let entity = cx.entity();
        cx.defer(move |cx| mini::open(entity, cx));
    }

    pub fn apply_strips(&mut self, cx: &mut Context<Self>) {
        let entity = cx.entity();
        cx.defer(move |cx| strip::apply(entity, cx));
    }

    pub fn app(&self, key: &str) -> Option<&PcApp> {
        self.apps.iter().find(|a| a.key == key)
    }

    /// Apps worth offering controls for: ordinary ones and guarded games.
    pub fn choosable(&self) -> Vec<&PcApp> {
        let mut list: Vec<&PcApp> = self
            .apps
            .iter()
            .filter(|a| matches!(a.kind, Kind::App | Kind::Game))
            .collect();
        list.sort_by(|a, b| b.ram.cmp(&a.ram).then_with(|| a.key.cmp(&b.key)));
        list
    }

    fn busiest(&self) -> Option<&PcApp> {
        self.choosable()
            .into_iter()
            .max_by(|a, b| a.cpu.total_cmp(&b.cpu))
    }

    pub fn limits(&self, key: &str) -> Limits {
        self.wanted.get(key).cloned().unwrap_or_default()
    }

    pub fn name_of(&self, key: &str) -> String {
        if key == OTHERS {
            "All other apps".to_owned()
        } else {
            self.app(key)
                .map_or_else(|| key.to_owned(), |a| a.name.clone())
        }
    }

    /// Turning it off asks first.
    pub fn ask_guard(&mut self, on: bool) {
        if on {
            self.set_guard(true);
        } else if !self.settings.guard_off {
            self.dialog = Some(Dialog::GuardOff);
        }
    }

    fn set_guard(&mut self, on: bool) {
        self.settings.guard_off = !on;
        self.send(Command::Guard(on));
        self.note(if on {
            "Hang guard turned on"
        } else {
            "Hang guard turned off"
        });
        self.store_settings();
    }

    /// True while something that can crash or freeze is on.
    pub fn danger_on(&self) -> bool {
        self.wanted.contains_key(OTHERS) || self.wanted.values().any(Limits::is_dangerous)
    }

    /// The chosen language, or the one Windows shows.
    pub fn apply_language(&self) {
        let code = match self.settings.language.as_str() {
            "" if self.demo => "en".to_owned(),
            "" => {
                #[cfg(windows)]
                {
                    lang::from_locale(&crate::sys::locale()).to_owned()
                }
                #[cfg(not(windows))]
                {
                    "en".to_owned()
                }
            }
            chosen => chosen.to_owned(),
        };
        lang::set(&code);
    }

    pub fn apply_warnings(&mut self) {
        let s = &self.settings;
        let or = |value: u32, usual: f32| if value == 0 { usual } else { value as f32 };
        self.alerts.high_cpu = or(s.warn_cpu, conn_core::alerts::HIGH);
        self.alerts.high_memory = or(s.warn_ram, conn_core::alerts::HIGH);
        self.alerts.hold = match s.warn_hold {
            0 => conn_core::alerts::HOLD,
            n => u64::from(n),
        };
    }

    fn note(&mut self, text: &str) {
        if !self.demo {
            keep_log(text);
        }
        self.log.insert(0, (Instant::now(), text.to_owned()));
        self.log.truncate(50);
    }

    fn plan(&self) -> Plan {
        (self.wanted.clone(), self.chosen.clone())
    }

    fn set_plan(&mut self, (wanted, chosen): Plan) {
        self.wanted = wanted;
        self.chosen = chosen;
        let (wanted, chosen) = self.plan();
        self.send(Command::Want { wanted, chosen });
    }

    /// Whether Conn leaves this app alone. A game with anti-cheat is opened
    /// only by your own yes, and security software never is.
    pub fn locked(&self, app: &PcApp) -> bool {
        app.kind.locked() && !self.overridden(app)
    }

    /// A game with anti-cheat you chose to change anyway.
    pub fn overridden(&self, app: &PcApp) -> bool {
        app.kind == Kind::Game && self.allowed.contains(&app.key)
    }

    /// Stop changing a game with anti-cheat and put it back.
    pub fn respect_anti_cheat(&mut self, key: &str) {
        let (mut wanted, chosen) = self.plan();
        wanted.remove(key);
        self.set_plan((wanted, chosen));
        self.allowed.remove(key);
        self.send(Command::Allow(self.allowed.clone()));
        self.note(&format!(
            "Anti-cheat rules on again for {}",
            self.name_of(key)
        ));
    }

    /// Ask for new limits. Dangerous steps wait for a yes.
    pub fn propose(&mut self, key: &str, limits: Limits) {
        if self.app(key).is_some_and(|a| self.locked(a)) {
            return;
        }
        let limits = limits.clamped(key == OTHERS, self.cores);
        let old = self.limits(key);
        if limits == old {
            return;
        }
        let tighter =
            |new: Option<u64>, old: Option<u64>| new.is_some_and(|n| old.is_none_or(|o| n < o));
        let dangerous = (limits.paused && !old.paused)
            || tighter(limits.ram_total, old.ram_total)
            || tighter(limits.ram_loaded, old.ram_loaded)
            || limits.ram_keep.unwrap_or(0) > old.ram_keep.unwrap_or(0)
            || (limits.priority == REALTIME && old.priority != REALTIME)
            || (key == OTHERS && old.is_neutral());
        if dangerous {
            self.dialog = Some(Dialog::Change {
                key: key.to_owned(),
                limits,
            });
        } else {
            self.commit(key, limits);
        }
    }

    fn commit(&mut self, key: &str, limits: Limits) {
        self.undo.push(self.plan());
        let summary = limits.summary();
        let what = if summary.is_empty() {
            format!("{} back to normal", self.name_of(key))
        } else {
            format!("{}: {summary}", self.name_of(key))
        };
        self.marks.push((self.samples, what.clone()));
        self.note(&what);
        let (mut wanted, chosen) = self.plan();
        if limits.is_neutral() {
            wanted.remove(key);
        } else {
            wanted.insert(key.to_owned(), limits);
        }
        self.set_plan((wanted, chosen));
    }

    pub fn ask_give_all(&mut self, key: &str) {
        self.dialog = Some(Dialog::GiveAll {
            key: key.to_owned(),
        });
    }

    /// Follow each app's handles, processes and windows, from the facts of
    /// the Processes page.
    fn watch_leaks(&mut self) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let info = &self.info;
        let handles: Vec<(&str, u64)> = self
            .apps
            .iter()
            .map(|a| {
                let total = a
                    .procs
                    .iter()
                    .filter_map(|p| info.get(&p.pid))
                    .map(|i| u64::from(i.handles))
                    .sum();
                (a.key.as_str(), total)
            })
            .collect();
        self.growing_handles = self.handle_trend.growing(now, handles.into_iter());
        self.growing_children = self.child_trend.growing(
            now,
            self.apps
                .iter()
                .map(|a| (a.key.as_str(), a.procs.len() as u64)),
        );
        for app in &self.apps {
            if app
                .procs
                .iter()
                .any(|p| info.get(&p.pid).is_some_and(|i| !i.windows.is_empty()))
            {
                self.windowed.insert(app.key.clone(), now);
            }
        }
        self.windowed
            .retain(|key, _| self.apps.iter().any(|a| a.key == *key));
    }

    /// What keeps growing in this app, unless the user said to ignore it.
    pub fn growth_of(&self, key: &str) -> Option<&'static str> {
        if self
            .settings
            .ignore_growth
            .split(',')
            .any(|ignored| ignored == key)
        {
            return None;
        }
        if self.growing.contains(key) {
            Some("memory growing")
        } else if self.growing_handles.contains(key) {
            Some("handles growing")
        } else if self.growing_children.contains(key) {
            Some("processes growing")
        } else {
            None
        }
    }

    /// An app that had windows, has had none for five minutes and still runs.
    pub fn leftover(&self, key: &str) -> bool {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.windowed.get(key).is_some_and(|seen| seen + 300 < now)
    }

    /// Whether this mark is shown in the process list.
    pub fn marks_on(&self, mark: &str) -> bool {
        !self.settings.marks_off.split(',').any(|off| off == mark)
    }

    pub fn ask_close(&mut self, key: &str) {
        self.dialog = Some(Dialog::Close {
            key: key.to_owned(),
        });
    }

    fn agree(&mut self) {
        let before = self.plan();
        match self.dialog.take() {
            Some(Dialog::Change { key, limits }) => {
                self.commit(&key, limits);
                self.keep = Some((Instant::now() + KEEP_FOR, before));
            }
            Some(Dialog::GiveAll { key }) => {
                self.undo.push(before.clone());
                let mut wanted = before.0.clone();
                wanted.insert(OTHERS.to_owned(), Limits::others_for_give_all());
                if self.app(&key).is_some_and(|a| !self.locked(a)) {
                    wanted.insert(key.clone(), Limits::chosen_for_give_all());
                } else {
                    wanted.remove(&key);
                }
                let what = format!("Give all to {}", self.name_of(&key));
                self.marks.push((self.samples, what.clone()));
                self.note(&what);
                self.set_plan((wanted, vec![key]));
                self.keep = Some((Instant::now() + KEEP_FOR, before));
            }
            Some(Dialog::Service { name, action }) => self.do_service(&name, action),
            Some(Dialog::Hotkey) => {}
            Some(Dialog::GuardOff) => self.set_guard(false),
            Some(Dialog::IgnoreAntiCheat { key }) => {
                self.allowed.insert(key.clone());
                self.send(Command::Allow(self.allowed.clone()));
                let words = format!("Anti-cheat rules ignored for {}", self.name_of(&key));
                self.marks.push((self.samples, words.clone()));
                self.note(&words);
            }
            Some(Dialog::DeleteStartup { place, name, title }) => {
                self.note(&format!("Deleted the startup entry {title}"));
                self.send(Command::DeleteStartup { place, name });
            }
            Some(Dialog::GameCheck { key }) => self.start_check(&key),
            Some(Dialog::FpsCheck { key }) => self.start_fps_check(&key),
            Some(Dialog::GetDriver) => self.open_link(DRIVER_PAGE),
            Some(Dialog::CloseGpu(apps)) => {
                for (name, pids) in apps {
                    self.note(&format!("Asked {name} to close"));
                    for pid in pids {
                        self.send(Command::Tool(Tool::Window {
                            pid,
                            action: conn_core::procs::WindowAction::Close,
                        }));
                    }
                }
            }
            Some(Dialog::RemoveParts) => {
                self.set_at_sign_in(false);
                self.send(Command::Helper(Some(false)));
                self.set_taskmgr(false);
            }
            Some(Dialog::End { pids, name }) => {
                self.note(&format!("Ended {name}"));
                self.picked = None;
                self.send(Command::End(pids));
            }
            Some(Dialog::Dump { pid, name }) => {
                self.note(&format!("Memory dump of {name}"));
                self.send(Command::Tool(Tool::Dump { pid, name }));
            }
            Some(Dialog::RestartExplorer) => {
                self.note("Restarted Windows Explorer");
                self.send(Command::Tool(Tool::RestartExplorer));
            }
            Some(Dialog::Run { who, all }) => {
                let line = self.input.trim().to_owned();
                if line.is_empty() {
                    self.dialog = Some(Dialog::Run { who, all });
                } else if who < 2 {
                    self.note(&format!("Ran {line}"));
                    let admin = who == 1;
                    self.send(Command::Tool(Tool::Run { line, admin }));
                } else {
                    let trusted = who == 3;
                    self.note(&format!(
                        "Ran {line} as {}",
                        if trusted {
                            "TrustedInstaller"
                        } else {
                            "SYSTEM"
                        }
                    ));
                    self.send(Command::Tool(Tool::RunElevated { line, trusted, all }));
                }
            }
            Some(Dialog::FindLock) => {
                let path = self.input.trim().trim_matches('"').to_owned();
                if path.is_empty() {
                    self.dialog = Some(Dialog::FindLock);
                } else {
                    self.send(Command::Tool(Tool::Locks(path)));
                }
            }
            Some(Dialog::RunOther) => {
                let line = self.input.trim().to_owned();
                if line.is_empty() {
                    self.dialog = Some(Dialog::RunOther);
                } else {
                    self.note(&format!("Ran {line} as another user"));
                    self.send(Command::Tool(Tool::RunAs(line)));
                }
            }
            Some(Dialog::SignOut { session, user }) => {
                self.note(&format!("Signed out {user}"));
                self.picked = None;
                self.send(Command::Tool(Tool::SignOut(session)));
            }
            Some(Dialog::Words(which)) => {
                let typed = self.input.trim().trim_matches('"').to_owned();
                match which {
                    Words::DeviceName(key) => self.name_device(&key, &typed),
                    Words::HistoryDates => self.show_dates(&typed),
                    Words::HistoryFolder => {
                        self.settings.history_folder = typed;
                        self.store_history();
                    }
                    Words::HideRules => self.settings.hide_rules = typed,
                    Words::FileManager => self.settings.file_manager = typed,
                }
                self.store_settings();
            }
            Some(Dialog::Note { key, .. }) => {
                let note = self.input.clone();
                self.set_note(&key, &note);
            }
            Some(Dialog::SelfTest) => {
                self.all_off();
                let folder = processes::documents().unwrap_or_else(std::env::temp_dir);
                let _ = std::fs::create_dir_all(&folder);
                self.testing = Some(Vec::new());
                self.note("Started the self test");
                self.send(Command::SelfTest(folder.join("Conn self test.txt")));
            }
            Some(Dialog::ClearHistory) => {
                self.records.clear();
                self.follow = None;
                self.moment = None;
                self.note("Cleared the history");
                self.send(Command::ClearHistory);
            }
            Some(Dialog::Found { .. }) => {}
            Some(Dialog::Cut(connection)) => {
                if let Some(remote) = connection.remote {
                    self.note(&format!("Cut the connection to {remote}"));
                }
                self.send(Command::Close(connection));
            }
            Some(Dialog::Close { key }) => {
                if let Some(app) = self.app(&key)
                    && app.kind == Kind::App
                {
                    let pids = app.procs.iter().map(|p| p.pid).collect();
                    let what = format!("Closed {}", app.name);
                    self.note(&what);
                    self.send(Command::End(pids));
                }
            }
            None => {}
        }
    }

    fn do_service(&mut self, name: &str, action: Action) {
        let what = match action {
            Action::Start => format!("Start service {name}"),
            Action::Stop => format!("Stop service {name}"),
            Action::Restart => format!("Restart service {name}"),
            Action::SetStart(kind) => format!("Service {name} starts: {}", kind.name()),
            Action::Delete => format!("Delete service {name}"),
        };
        self.note(&what);
        self.send(Command::Service {
            name: name.to_owned(),
            action,
        });
    }

    pub fn do_startup(&mut self, place: Place, name: &str, on: bool) {
        let word = if on { "on" } else { "off" };
        self.note(&format!("Startup entry {name} switched {word}"));
        self.send(Command::Startup {
            place,
            name: name.to_owned(),
            on,
        });
    }

    pub fn open(&mut self, page: Page) {
        if page != self.page {
            self.page = page;
            self.filter.clear();
            self.filter_past.clear();
            self.composing = None;
            self.moment = None;
            self.picked = None;
            self.menu = None;
            self.frozen = None;
            self.panel = processes::Panel::None;
            self.marked.clear();
            self.held = None;
            if self.settings.reopen_page {
                self.settings.last_page = page.name().to_owned();
                self.store_settings();
            }
            self.send(Command::Watch(page.watch()));
            if page == Page::Performance {
                self.send(Command::ReadFacts);
            }
        }
    }

    fn revert(&mut self) {
        if let Some((_, plan)) = self.keep.take() {
            self.set_plan(plan);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    fn undo_last(&mut self) {
        if let Some(plan) = self.undo.pop() {
            self.keep = None;
            self.note("Undid the last change");
            self.set_plan(plan);
        }
    }

    pub fn all_off(&mut self) {
        self.drop_check();
        self.wanted.clear();
        self.chosen.clear();
        self.undo.clear();
        self.keep = None;
        self.marks.push((self.samples, "ALL OFF".to_owned()));
        self.note("ALL OFF: everything went back to how it was");
        self.allowed.clear();
        self.send(Command::Allow(BTreeSet::new()));
        self.send(Command::AllOff);
    }

    fn switch_theme(&mut self) {
        self.theme = if self.theme.light {
            theme::dark()
        } else {
            theme::light()
        };
        self.settings.light = self.theme.light;
        self.store_settings();
    }

    fn accept(&mut self) {
        self.accepted = true;
        if !self.demo {
            let file = accepted_file();
            let saved = file
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&file, "1"));
            if saved.is_err() {
                self.notice = Some("Your answer could not be saved.".to_owned());
            }
        }
    }

    /// Typing into a dialog's box. Ctrl+V pastes.
    fn type_input(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "enter" {
            self.agree();
        } else if key == "backspace" {
            self.input.pop();
        } else if event.keystroke.modifiers.control
            && key == "v"
            && let Some(words) = cx.read_from_clipboard().and_then(|c| c.text())
        {
            let line = words.lines().next().unwrap_or("");
            self.input.extend(line.chars().take(400));
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let keys = &event.keystroke.modifiers;
        // Tab walks the things to press; in a dialog, only the dialog's.
        if key == "tab" && !keys.control {
            for _ in 0..500 {
                if keys.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                let held = self.dialog.is_some() || self.columns_open() || self.menu.is_some();
                if !held || self.dialog_focus.contains_focused(window, cx) {
                    break;
                }
            }
            return;
        }
        // Enter and Space on a button are the button's.
        if matches!(key, "enter" | "space") && window.focused(cx).is_some_and(|f| f != self.focus) {
            return;
        }
        if matches!(self.dialog, Some(Dialog::Hotkey)) {
            // The letter is the shortcut, not typing.
            cx.stop_propagation();
            // Ctrl+Alt and one letter or digit, but not 0, which is ALL OFF's.
            let usable = key.len() == 1 && key.chars().all(|c| c.is_ascii_alphanumeric());
            if keys.control && keys.alt && usable && key != "0" {
                self.settings.hotkey_key = key.to_uppercase();
                self.store_settings();
                #[cfg(windows)]
                if !self.demo {
                    crate::tray::hotkey(self.settings.hotkey, &self.settings.hotkey_key);
                }
                self.dialog = None;
            } else if key == "escape" {
                self.dialog = None;
            }
            return;
        }
        // Ctrl+1 to Ctrl+9 and Ctrl+0 open the pages in the rail's order.
        if keys.control
            && !keys.alt
            && let Ok(number) = key.parse::<usize>()
        {
            let index = number.checked_sub(1).unwrap_or(9);
            if let Some(page) = Page::ALL.get(index).copied()
                && self.dialog.is_none()
            {
                self.open(page);
            }
            return;
        }
        if keys.control && key == "z" && self.dialog.is_none() {
            // On a page being searched, take back the typing first.
            match self.filter_past.pop().filter(|_| self.searches()) {
                Some(before) => self.filter = before,
                None => self.undo_last(),
            }
            return;
        }
        if keys.control && key == "f" && self.dialog.is_none() {
            if !matches!(
                self.page,
                Page::Processes | Page::Services | Page::Startup | Page::Network | Page::Settings
            ) {
                self.open(Page::Processes);
            }
            self.remember_search();
            self.filter.clear();
            return;
        }
        if key == "escape" {
            if self.menu.take().is_some() {
                window.focus(&self.focus, cx);
                return;
            }
            if self.dialog.take().is_none()
                && std::mem::take(&mut self.panel) == processes::Panel::None
            {
                let nothing = self.filter.is_empty() && self.picked.is_none();
                self.remember_search();
                self.filter.clear();
                self.picked = None;
                #[cfg(windows)]
                if nothing && self.settings.esc_hides && !self.demo {
                    crate::sys::hide_window();
                }
                let _ = nothing;
            }
            return;
        }
        if matches!(
            self.dialog,
            Some(
                Dialog::Run { .. }
                    | Dialog::RunOther
                    | Dialog::FindLock
                    | Dialog::Note { .. }
                    | Dialog::Words(_)
            )
        ) {
            self.type_input(event, cx);
            return;
        }
        // The graphs of History: arrows move through time, + and - zoom.
        if self.page == Page::History && self.dialog.is_none() {
            match key {
                "left" => self.pan(0.25),
                "right" => self.pan(-0.25),
                "up" | "+" | "=" => self.zoom(true),
                "down" | "-" => self.zoom(false),
                _ => {}
            }
            return;
        }
        if !self.searches() || self.dialog.is_some() {
            return;
        }
        // Shift and a letter goes to the first service that starts with it.
        if self.page == Page::Services
            && keys.shift
            && self.filter.is_empty()
            && key.len() == 1
            && key.chars().all(|c| c.is_ascii_alphabetic())
        {
            cx.stop_propagation();
            let found = self
                .service_rows()
                .iter()
                .position(|s| s.display.to_lowercase().starts_with(key));
            if let Some(at) = found {
                self.service_scroll
                    .scroll_to_item(at, gpui::ScrollStrategy::Top);
            }
            return;
        }
        // Letters arrive through the text input, so input methods work.
        if key == "backspace" {
            self.remember_search();
            self.filter.pop();
        }
    }

    /// An app's own icon, or a glyph in the same tile.
    pub fn app_tile(&self, key: &str, side: f32) -> AnyElement {
        let t = &self.theme;
        let base = div()
            .flex_rtl()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(side))
            .rounded(px((side * 0.28).round()))
            .bg(t.well)
            .border_1()
            .border_color(t.line);
        if let Some(image) = self.icons.get(key) {
            return base
                .child(img(image.clone()).size(px((side * 0.66).round())))
                .into_any_element();
        }
        let glyph = match key {
            OTHERS => Some("app_all"),
            "fortniteclient-win64-shipping.exe" => Some("app_fn"),
            "hd-player.exe" => Some("app_bs"),
            "chrome.exe" => Some("app_ch"),
            "discord.exe" => Some("app_dc"),
            "obs64.exe" => Some("app_ob"),
            _ => None,
        };
        match glyph {
            Some(name) => base.child(icon(name, (side * 0.56).round(), t.t1)),
            None => {
                let letter: String = self.name_of(key).chars().take(1).collect();
                base.child(strong(letter, (side * 0.45).round(), t.t1))
            }
        }
        .into_any_element()
    }

    /// `room` is the window height; a short window gets a tighter rail.
    fn rail(&self, room: gpui::Pixels, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let (high, gap) = if room < px(800.) {
            (44., 3.)
        } else {
            (58., 6.)
        };
        let at = Page::ALL.iter().position(|p| *p == self.page).unwrap_or(0);
        // The room a line between two groups takes, under the item's gap.
        let line = 1. + gap;
        let before = Page::GROUPS.iter().filter(|g| **g <= at).count();
        let top = at as f32 * (high + gap) + before as f32 * line;
        let highlight = div()
            .absolute()
            .left(px(7.))
            .w(px(70.))
            .h(px(high))
            .rounded(px(16.))
            .bg(t.pill)
            .with_spring("nav-glide", theme::glide().to(top), move |el, v| {
                el.top(px(v))
            });
        let items = Page::ALL.into_iter().enumerate().map(|(i, page)| {
            let ink = if page == self.page { t.pill_ink } else { t.t2 };
            div()
                .id(("nav", i))
                .flex_rtl()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(2.))
                .h(px(high))
                .mb(px(gap))
                .mx(px(7.))
                .rounded(px(16.))
                .cursor_pointer()
                .when(page != self.page, |el| {
                    el.hover(|s| s.bg(Theme::alpha(t.t1, 0.08)))
                })
                .child(icon(page.icon(), if high < 50. { 16. } else { 20. }, ink))
                .child(strong(
                    page.short(),
                    if high < 50. { 10.5 } else { 11.5 },
                    ink,
                ))
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.open(page);
                    cx.notify();
                }))
        });
        let items = items.enumerate().flat_map(|(i, item)| {
            let divider = Page::GROUPS.contains(&i).then(|| {
                div()
                    .h(px(1.))
                    .mx(px(18.))
                    .mb(px(gap))
                    .bg(t.line)
                    .into_any_element()
            });
            divider.into_iter().chain([item.into_any_element()])
        });
        card(&t)
            .w(px(86.))
            .flex_none()
            .h_full()
            .items_stretch()
            .child(
                div()
                    .flex_rtl()
                    .justify_center()
                    .pt(px(gap * 2.))
                    .pb(px(gap * 2.))
                    .child(tile(
                        "logo",
                        if high < 50. { 40. } else { 48. },
                        t.acc,
                        gpui::white(),
                    )),
            )
            .child(div().relative().child(highlight).children(items))
    }

    /// Conn's own title bar, so that the glass reaches the top edge. Windows
    /// still moves, snaps and closes the window through these areas.
    fn title_bar(&self, maximized: bool) -> impl IntoElement {
        let t = self.theme;
        let button = |id: &'static str, area, mark: AnyElement| {
            let close = matches!(area, WindowControlArea::Close);
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(46.))
                .h_full()
                .occlude()
                .hover(move |s| s.bg(if close { t.badbg } else { t.glass }))
                .window_control_area(area)
                .child(mark)
        };
        let square = div()
            .size(px(if maximized { 8. } else { 10. }))
            .border_1()
            .border_color(t.t2);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(36.))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .h_full()
                    .items_center()
                    .gap(px(9.))
                    .pl(px(18.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon("logo", 16., t.acc))
                    .child(strong("Conn", 12.5, t.t1)),
            )
            .child(button(
                "window-min",
                WindowControlArea::Min,
                div().w(px(10.)).h(px(1.)).bg(t.t2).into_any_element(),
            ))
            .child(button(
                "window-max",
                WindowControlArea::Max,
                square.into_any_element(),
            ))
            .child(button(
                "window-close",
                WindowControlArea::Close,
                icon("x", 14., t.t2),
            ))
    }

    /// The pages in a row along the top.
    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let items = Page::ALL.into_iter().enumerate().map(|(i, page)| {
            let on = page == self.page;
            let ink = if on { t.pill_ink } else { t.t2 };
            div()
                .id(("top-nav", i))
                .flex_rtl()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .h(px(36.))
                .rounded(px(12.))
                .cursor_pointer()
                .when(on, |el| el.bg(t.pill))
                .when(!on, |el| el.hover(|s| s.bg(Theme::alpha(t.t1, 0.08))))
                .child(icon(page.icon(), 16., ink))
                .child(strong(page.short(), 11.5, ink))
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.open(page);
                    cx.notify();
                }))
        });
        let items = items.enumerate().flat_map(|(i, item)| {
            let divider = Page::GROUPS
                .contains(&i)
                .then(|| div().w(px(1.)).my(px(6.)).bg(t.line).into_any_element());
            divider.into_iter().chain([item.into_any_element()])
        });
        card(&t)
            .flex_none()
            .row_rtl()
            .gap(px(4.))
            .p(px(5.))
            .children(items)
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let subtitle: String = match self.page {
            Page::Overview => {
                let mut parts = vec![format!("{} threads", self.cores)];
                if self.reading.ram_total > 0 {
                    parts.push(format!(
                        "{:.0} GB RAM",
                        self.reading.ram_total as f64 / (1u64 << 30) as f64
                    ));
                }
                parts.extend(self.gpu_name.clone());
                parts.join(", ")
            }
            Page::Controls => "Every control starts neutral. No presets.".to_owned(),
            Page::Processes if self.frozen.is_some() => {
                "Paused. The list is not moving.".to_owned()
            }
            Page::Processes => format!(
                "{} apps, {} processes",
                self.apps.len(),
                self.apps.iter().map(|a| a.procs.len()).sum::<usize>()
            ),
            Page::Safety => "What protects you while controls are on.".to_owned(),
            Page::Performance => "Each part of the PC, live.".to_owned(),
            Page::Services => format!(
                "{} services, {} running",
                self.services.len(),
                self.services
                    .iter()
                    .filter(|s| s.state == conn_core::services::State::Running)
                    .count()
            ),
            Page::Startup => format!(
                "{} entries, {} on",
                self.startup.len(),
                self.startup.iter().filter(|i| i.enabled).count()
            ),
            Page::Network => format!("{} connections and listeners", self.connections.len()),
            Page::History => "Readings kept on this PC.".to_owned(),
            Page::Settings => "How Conn behaves on this PC.".to_owned(),
        };
        let can_undo = self.can_undo();
        div()
            .flex_rtl()
            .flex_none()
            .items_center()
            .gap(px(14.))
            .h(px(56.))
            .child(tile(self.page.icon(), 52., t.acc, t.accink))
            .child(
                div()
                    .flex_rtl()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(strong(self.page.name(), 26., t.t1))
                    .child(text(subtitle, 13., t.t3).truncate()),
            )
            .when(self.demo, |el| {
                el.child(
                    div()
                        .flex_rtl()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .h(px(30.))
                        .px(px(12.))
                        .rounded(px(15.))
                        .border_1()
                        .border_dashed()
                        .border_color(t.line)
                        .child(icon("flask", 14., t.t3))
                        .child(text("Sample data, nothing changes", 12., t.t3)),
                )
            })
            .when(self.settings.guard_off, |el| {
                el.child(
                    div()
                        .id("guard-off")
                        .flex_rtl()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .h(px(30.))
                        .px(px(12.))
                        .rounded(px(15.))
                        .border_1()
                        .border_color(t.bad)
                        .bg(t.badbg)
                        .cursor_pointer()
                        .on_press(cx.listener(|this, _, _, cx| {
                            this.open(Page::Safety);
                            cx.notify();
                        }))
                        .child(icon("alert", 14., t.bad))
                        .child(strong("Hang guard off", 12., t.t1)),
                )
            })
            .child(
                button(
                    &t,
                    "theme",
                    if t.light { "moon" } else { "sun" },
                    if t.light { "Dark" } else { "Light" },
                    Look::Quiet,
                )
                .on_press(cx.listener(|this, _, _, cx| {
                    this.switch_theme();
                    cx.notify();
                })),
            )
            .child(
                button(&t, "undo", "undo", "Undo", Look::Quiet)
                    .when(!can_undo, |el| el.opacity(0.4))
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.undo_last();
                        cx.notify();
                    })),
            )
            .child(
                button(&t, "all-off", "power", "ALL OFF", Look::Danger).on_press(cx.listener(
                    |this, _, _, cx| {
                        this.all_off();
                        cx.notify();
                    },
                )),
            )
    }

    /// The strip under the header: the countdown, the red bar or a notice.
    /// One line of readings along the bottom of every page,
    fn status_bar(&self) -> gpui::Div {
        let t = self.theme;
        let r = &self.reading;
        let (disk, disk_unit) = widgets::rate(r.disk);
        let (net, net_unit) = widgets::net_rate(r.net);
        let mut words = vec![
            format!("CPU {:.0}%", r.cpu),
            format!(
                "RAM {} of {}",
                widgets::gigabytes(r.ram),
                widgets::gigabytes(r.ram_total)
            ),
        ];
        if let Some(gpu) = r.gpu {
            words.push(format!("GPU {gpu:.0}%"));
        }
        words.push(format!("Disk {disk} {disk_unit}"));
        words.push(format!("Network {net} {net_unit}"));
        div()
            .flex_rtl()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .px(px(6.))
            .children(words.into_iter().map(|w| widgets::text(w, 12., t.t3)))
    }

    fn bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let strip = |edge| {
            div()
                .flex_rtl()
                .flex_none()
                .items_center()
                .gap(px(12.))
                .h(px(52.))
                .px(px(18.))
                .rounded(px(18.))
                .border_1()
                .border_color(edge)
                .bg(t.badbg)
        };
        if let Some(check) = self.check_bar(cx) {
            return Some(check);
        }
        let (id, body): (&str, AnyElement) = if let Some((until, _)) = &self.keep {
            let left = until.saturating_duration_since(Instant::now()).as_secs() + 1;
            (
                "keep",
                strip(t.bad)
                    .child(icon("hourglass", 18., t.bad))
                    .child(
                        strong(format!("Keep this? It goes back in {left} s."), 14., t.t1).flex_1(),
                    )
                    .child(
                        button(&t, "keep", "check", "Keep", Look::Main)
                            .h(px(34.))
                            .on_press(cx.listener(|this, _, _, cx| {
                                this.keep = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        button(&t, "revert", "undo", "Put back", Look::Quiet)
                            .h(px(34.))
                            .on_press(cx.listener(|this, _, _, cx| {
                                this.revert();
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            )
        } else if self.danger_on() {
            (
                "danger",
                strip(t.bad)
                    .child(icon("alert", 18., t.bad))
                    .child(
                        strong(
                            "Danger controls are on. Apps can freeze or lose unsaved work.",
                            14.,
                            t.t1,
                        )
                        .flex_1(),
                    )
                    .into_any_element(),
            )
        } else if let Some(update) = self.update_bar(cx) {
            ("update", update)
        } else if let Some(notice) = &self.notice {
            (
                "notice",
                strip(t.acc)
                    .child(icon("info", 18., t.acct))
                    .child(
                        text(notice.clone(), 13.5, t.t1)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        button(&t, "dismiss", "x", "Dismiss", Look::Quiet)
                            .h(px(34.))
                            .on_press(cx.listener(|this, _, _, cx| {
                                this.notice = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            )
        } else {
            return None;
        };
        Some(
            div()
                .child(body)
                .with_animation(SharedString::from(id), theme::enter(320), |el, d| {
                    el.opacity(d)
                })
                .into_any_element(),
        )
    }

    fn sheet(&self, edge: gpui::Rgba, content: impl IntoElement, id: &'static str) -> AnyElement {
        let t = self.theme;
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
            .child(
                div()
                    .track_focus(&self.dialog_focus)
                    .w(px(560.))
                    .p(px(28.))
                    .rounded(px(28.))
                    .bg(t.solid)
                    .border_1()
                    .border_color(edge)
                    .shadow_lg()
                    .child(content)
                    .relative()
                    .with_animation(id, theme::enter(380), |el, d| {
                        el.opacity(d).top(px((1.0 - d) * 18.))
                    }),
            )
            .into_any_element()
    }

    fn overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        if !self.accepted {
            return Some(self.first_run(cx));
        }
        if self.dialog.is_none() {
            return self.check_sheet(cx).or_else(|| self.columns_popup(cx));
        }
        let dialog = self.dialog.as_ref()?;
        if matches!(dialog, Dialog::Hotkey) {
            let content = div()
                .flex_rtl()
                .flex_col()
                .gap(px(14.))
                .child(strong("Press the new keys", 25., t.t1))
                .child(text(
                    "Ctrl+Alt and a letter or digit. Esc keeps the old one.",
                    14.,
                    t.t2,
                ));
            return Some(self.sheet(t.acc, content, "hotkey-sheet"));
        }
        match dialog {
            Dialog::Run { who, all } => return Some(self.input_sheet(Some((*who, *all)), cx)),
            Dialog::RunOther | Dialog::FindLock | Dialog::Note { .. } | Dialog::Words(_) => {
                return Some(self.input_sheet(None, cx));
            }
            Dialog::Found { title, lines } => return Some(self.found_sheet(title, lines, cx)),
            _ => {}
        }
        let row = |name: &'static str, label: &str, value: &str| {
            div()
                .flex_rtl()
                .items_center()
                .gap(px(10.))
                .h(px(38.))
                .border_t_1()
                .border_color(t.line)
                .child(icon(name, 16., t.acct))
                .child(text(label.to_owned(), 14., t.t2).flex_1().min_w_0())
                .child(strong(value.to_owned(), 14., t.t1))
        };
        let (title, rows, worst, yes): (String, Vec<gpui::Div>, &str, &str) = match dialog {
            Dialog::GiveAll { key } => {
                let name = self.name_of(key);
                let own = if self.app(key).is_some_and(|a| a.kind.locked()) {
                    "Not touched, anti-cheat"
                } else {
                    "High CPU and GPU priority"
                };
                (
                    format!("Give everything to {name}?"),
                    vec![
                        row("app_fn", "This app", own),
                        row("gpu", "Other apps, GPU", "Low priority"),
                        row("cpu", "Other apps, CPU", "15% each, efficiency on"),
                        row("ram", "Other apps, RAM and disk", "Low priority"),
                        row("shield", "Windows and security software", "Not touched"),
                    ],
                    "Other apps freeze or stutter. The PC can stop answering. The hang guard will try to let go.",
                    "Give all",
                )
            }
            Dialog::Change { key, limits } => (
                format!("Change {}?", self.name_of(key)),
                vec![row("controls", "After this", &limits.summary())],
                if limits.paused {
                    "The app stops completely until you resume it. It can lose its connection."
                } else if limits.ram_total.is_some() {
                    "The app can crash when it asks for more memory. Unsaved work is lost."
                } else if limits.ram_loaded.is_some() {
                    "The app gets much slower and can stutter."
                } else if limits.ram_keep.is_some() {
                    "Memory kept for this app is taken from everything else. Other apps can stutter."
                } else if limits.priority == REALTIME {
                    "Realtime can starve Windows. The mouse and keyboard can stop answering."
                } else {
                    "Every other app slows down at once."
                },
                "Apply",
            ),
            Dialog::Service { name, action } => {
                let shown = self
                    .services
                    .iter()
                    .find(|service| service.name == *name)
                    .map_or(name.as_str(), |service| service.display.as_str());
                let (verb, yes) = match action {
                    Action::Stop => ("Stop", "Stop it"),
                    Action::Restart => ("Restart", "Restart it"),
                    Action::Delete => ("Delete", "Delete it"),
                    _ => ("Disable", "Disable it"),
                };
                (
                    format!("{verb} {shown}?"),
                    vec![row("services", "Service", name)],
                    if *action == Action::Delete {
                        "The program that installed it can stop working, and Conn cannot put it back. A note of what it was is saved in Conn's folder."
                    } else if matches!(action, Action::SetStart(_)) {
                        "Programs that need it stop working, also after a restart. Set it back here to undo."
                    } else {
                        "Programs that depend on it can stop working or lose unsaved work."
                    },
                    yes,
                )
            }
            Dialog::DeleteStartup { title, place, .. } => (
                format!("Delete {title}?"),
                vec![row("startup", "Kind", place.name())],
                "The app no longer starts by itself, and some stop updating. A copy is saved in Conn's folder.",
                "Delete it",
            ),
            Dialog::GameCheck { key } => (
                format!("Check GPU priority in {}?", self.name_of(key)),
                vec![
                    row("hourglass", "Time to switch to the game", "10 s"),
                    row("gpu", "Measured as things are", "20 s"),
                    row("gpu", "Measured with other apps on Low", "20 s"),
                ],
                "Other apps can stutter for 20 seconds. The game is not changed if it has anti-cheat.",
                "Start",
            ),
            Dialog::FpsCheck { key } => (
                format!("Check frames in {}?", self.name_of(key)),
                vec![
                    row("hourglass", "Time to switch to the game", "10 s"),
                    row("gauge", "Measured with your controls off", "30 s"),
                    row("gauge", "Measured with your controls on", "30 s"),
                ],
                "Stay in the same spot in the game. Your controls come off for half a minute. The game is only listened to.",
                "Start",
            ),
            Dialog::GetDriver => (
                "Get the PawnIO driver?".to_owned(),
                vec![
                    row(
                        "download",
                        "Opens its author's download page",
                        "github.com/namazso",
                    ),
                    row("lock", "It runs inside Windows", "Signed driver"),
                ],
                "Anti-cheat may object. FACEIT has blocked older PawnIO versions, and Conn could not confirm that Fortnite's Easy Anti-Cheat accepts it. Remove it from Windows' list of apps if a game complains.",
                "Open the page",
            ),
            Dialog::IgnoreAntiCheat { key } => (
                format!("Ignore anti-cheat for {}?", self.name_of(key)),
                vec![
                    row(
                        "sliders",
                        "Your controls reach the game",
                        "Ordinary Windows calls",
                    ),
                    row("lock", "Still off", "Pause, GPU limit"),
                    row("shield", "If the anti-cheat refuses", "Nothing changes"),
                ],
                "The game can ban your account. Conn does not hide from the anti-cheat.",
                "Ignore anti-cheat",
            ),
            Dialog::GuardOff => (
                "Turn the hang guard off?".to_owned(),
                vec![
                    row(
                        "hourglass",
                        "Stops letting go by itself",
                        "Hang or full memory",
                    ),
                    row("power", "Still works", "Ctrl+Alt+0, ALL OFF"),
                ],
                "A limit that is too hard can freeze the PC and nothing will lift it for you. You may have to hold the power button and lose unsaved work.",
                "Turn it off",
            ),
            Dialog::CloseGpu(apps) => (
                "Close these programs?".to_owned(),
                apps.iter()
                    .take(8)
                    .map(|(name, _)| row("x_box", name, "Asked to close"))
                    .collect(),
                "A program that does not ask before closing loses unsaved work.",
                "Close them",
            ),
            Dialog::RemoveParts => (
                "Remove Conn's system parts?".to_owned(),
                vec![
                    row("x_box", "Background service", "Removed"),
                    row("x_box", "Task Manager", "Windows' own again"),
                    row("x_box", "Start at sign in", "Off"),
                ],
                "Your settings and history stay. Removing the service needs administrator rights.",
                "Remove them",
            ),
            Dialog::Cut(connection) => (
                "Cut this connection?".to_owned(),
                vec![row(
                    "net",
                    "To",
                    &connection
                        .remote
                        .map_or_else(String::new, |r| r.to_string()),
                )],
                "A download, call or game on this connection drops.",
                "Cut it",
            ),
            Dialog::End { pids, name } => (
                format!("End {name}?"),
                vec![row("x_box", "Processes to end", &pids.len().to_string())],
                "Unsaved work in this program is lost. There is no undo.",
                "End it",
            ),
            Dialog::SignOut { user, .. } => (
                format!("Sign out {user}?"),
                vec![row("power", "Their programs", "All closed")],
                "Everything they have not saved is lost. There is no undo.",
                "Sign them out",
            ),
            Dialog::SelfTest => (
                "Test my controls?".to_owned(),
                vec![
                    row("gauge", "Takes", "3 to 6 minutes"),
                    row("save", "Report", "Documents, Conn self test.txt"),
                ],
                "Puts ALL OFF, then loads the processor, memory and graphics card hard. Small windows open. Close games and browsers first and do not use the PC. Run as administrator to include the power limit.",
                "Start",
            ),
            Dialog::ClearHistory => (
                "Clear the history?".to_owned(),
                vec![row("x_box", "Records removed", "All of them")],
                "Every kept reading is deleted. There is no undo.",
                "Clear it",
            ),
            Dialog::Dump { name, .. } => (
                format!("Save the memory of {name}?"),
                vec![row("folder", "Saved in", "Conn's folder, dumps")],
                "The file holds what the program held, which can include passwords and messages. Do not send it to anyone you do not trust.",
                "Save it",
            ),
            Dialog::RestartExplorer => (
                "Restart Windows Explorer?".to_owned(),
                vec![row("window", "Taskbar and desktop", "Restarted")],
                "Open folder windows close, and a file copy that is running stops.",
                "Restart it",
            ),
            // Shown above with their own sheets.
            Dialog::Run { .. }
            | Dialog::RunOther
            | Dialog::FindLock
            | Dialog::Note { .. }
            | Dialog::Words(_)
            | Dialog::Found { .. }
            | Dialog::Hotkey => {
                return None;
            }
            Dialog::Close { key } => {
                let count = self.app(key).map_or(0, |a| a.procs.len());
                (
                    format!("Close {}?", self.name_of(key)),
                    vec![row("x_box", "Processes to end", &count.to_string())],
                    "Unsaved work in this app is lost. There is no undo.",
                    "Close app",
                )
            }
        };
        // A check only measures, so it is not dressed as a danger.
        let calm = matches!(dialog, Dialog::GameCheck { .. } | Dialog::FpsCheck { .. });
        let edge = if calm { t.acc } else { t.bad };
        // Only control changes come back by themselves.
        let footer = if calm {
            "Everything goes back when the check ends. ALL OFF stops it."
        } else if matches!(dialog, Dialog::GuardOff) {
            "It stays off until you turn it on again."
        } else if matches!(dialog, Dialog::GetDriver) {
            "You install it yourself. Conn never installs a driver."
        } else if !matches!(dialog, Dialog::Change { .. } | Dialog::GiveAll { .. }) {
            "Danger confirms cannot be switched off."
        } else {
            "It goes back by itself in 15 seconds unless you press Keep. Danger confirms cannot be switched off."
        };
        let content = div()
            .flex_rtl()
            .flex_col()
            .gap(px(14.))
            .children((!calm).then(|| {
                div().flex_rtl().child(
                    div()
                        .flex_rtl()
                        .items_center()
                        .gap(px(6.))
                        .px(px(10.))
                        .h(px(26.))
                        .rounded(px(13.))
                        .border_1()
                        .border_color(t.bad)
                        .child(icon("alert", 13., t.bad))
                        .child(strong("DANGER", 12., t.bad)),
                )
            }))
            .child(strong(title, 25., t.t1))
            .child(div().flex_rtl().flex_col().children(rows))
            .child(
                div()
                    .flex_rtl()
                    .gap(px(12.))
                    .p(px(14.))
                    .rounded(px(14.))
                    .bg(if calm { t.well } else { t.badbg })
                    .child(if calm {
                        icon("gauge", 18., t.acct)
                    } else {
                        icon("flame", 18., t.bad)
                    })
                    .child(
                        text(
                            if calm {
                                worst.to_string()
                            } else {
                                format!("Worst case: {worst}")
                            },
                            13.5,
                            t.t1,
                        )
                        .flex_1()
                        .min_w_0(),
                    ),
            )
            .child(
                div()
                    .flex_rtl()
                    .justify_end()
                    .gap(px(10.))
                    .child(
                        button(&t, "no", "x", "Cancel", Look::Quiet).on_press(cx.listener(
                            |this, _, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button(&t, "yes", "bolt", yes.to_owned(), Look::Main).on_press(
                            cx.listener(|this, _, _, cx| {
                                this.agree();
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(text(footer, 12., t.t3));
        Some(self.sheet(edge, content, "danger-sheet"))
    }

    /// Ask for a program to run, or for a file to look up.
    fn input_sheet(&self, run: Option<(u8, bool)>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (title, hint, yes) = match (run, &self.dialog) {
            (Some(_), _) => (
                "Run a program",
                "A program, folder, document or command",
                "Run",
            ),
            (None, Some(Dialog::Words(Words::DeviceName(_)))) => (
                "Name this part",
                "The name shown in the list on Performance. Empty puts Windows' name back.",
                "Save",
            ),
            (None, Some(Dialog::Words(Words::HistoryDates))) => (
                "Show these days",
                "Like 2026-12-01 to 2026-12-03. Times too: 2026-12-01 14:00 to 2026-12-01 16:00.",
                "Show",
            ),
            (None, Some(Dialog::Words(Words::HistoryFolder))) => (
                "Keep history in",
                "A folder's full path. The history moves there. Empty is Conn's own folder.",
                "Save",
            ),
            (None, Some(Dialog::Words(Words::HideRules))) => (
                "Hidden programs",
                "File names to keep out of the list, with commas. Empty shows all.",
                "Save",
            ),
            (None, Some(Dialog::Words(Words::FileManager))) => (
                "File manager",
                "The full path of a program that opens folders. Empty is Explorer.",
                "Save",
            ),
            (None, Some(Dialog::Note { .. })) => (
                "Your note",
                "A few words to remember it by. Empty removes them.",
                "Save",
            ),
            (None, Some(Dialog::RunOther)) => (
                "Run as another user",
                "A program. Windows then asks for the name and password.",
                "Run",
            ),
            (None, _) => (
                "What is using it?",
                "The full path of a file or folder. Ctrl+V pastes.",
                "Look",
            ),
        };
        let words = if self.input.is_empty() {
            text(hint, 14., t.t3)
        } else {
            text(format!("{}|", self.input), 14., t.t1)
        };
        let content = div()
            .flex_rtl()
            .flex_col()
            .gap(px(14.))
            .child(strong(title, 23., t.t1))
            .child(
                div()
                    .flex_rtl()
                    .items_center()
                    .min_h(px(44.))
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(t.line)
                    .bg(t.well)
                    .child(words.min_w_0().flex_1()),
            )
            .when_some(run, |el, (who, all)| {
                let names: &[&str] = if self.elevated {
                    &["Ordinary", "Administrator", "SYSTEM", "TrustedInstaller"]
                } else {
                    &["Ordinary", "Administrator"]
                };
                el.child(self.segments(
                    "run-as-level",
                    names,
                    usize::from(who),
                    124.,
                    true,
                    move |this, i| {
                        this.dialog = Some(Dialog::Run { who: i as u8, all });
                    },
                    cx,
                ))
                .when(who >= 2, |el| {
                    el.child(text(
                        "DANGER. It can change or delete any part of Windows, with nothing to stop it. Run only a program you trust completely.",
                        13.,
                        t.bad,
                    ))
                    .child(
                        div()
                            .id("all-privileges")
                            .flex_rtl()
                            .items_center()
                            .gap(px(10.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .flex_rtl()
                                    .items_center()
                                    .justify_center()
                                    .size(px(22.))
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(if all { t.acc } else { t.t3 })
                                    .when(all, |el| {
                                        el.bg(t.acc).child(icon("check", 15., t.accink))
                                    }),
                            )
                            .child(text("With every privilege switched on", 14., t.t2))
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.dialog = Some(Dialog::Run { who, all: !all });
                                cx.notify();
                            })),
                    )
                })
                .when(!self.elevated, |el| {
                    el.child(text(
                        "Run Conn as administrator to start programs as SYSTEM or TrustedInstaller.",
                        12.,
                        t.t3,
                    ))
                })
            })
            .child(
                div()
                    .flex_rtl()
                    .justify_end()
                    .gap(px(10.))
                    .child(
                        button(&t, "no", "x", "Cancel", Look::Quiet).on_press(cx.listener(
                            |this, _, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button(&t, "yes", "check", yes, Look::Main).on_press(cx.listener(
                            |this, _, _, cx| {
                                this.agree();
                                cx.notify();
                            },
                        )),
                    ),
            );
        self.sheet(t.line, content, "input-sheet")
    }

    fn found_sheet(&self, title: &str, lines: &[String], cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let copy = lines.join("\n");
        let empty = lines.is_empty();
        let content =
            div()
                .flex_rtl()
                .flex_col()
                .gap(px(14.))
                .child(strong(title.to_owned(), 19., t.t1))
                .child(
                    div()
                        .id("found")
                        .flex_rtl()
                        .flex_col()
                        .max_h(px(340.))
                        .overflow_y_scroll()
                        .when(empty, |el| el.child(text("Nothing to show.", 14., t.t2)))
                        .children(lines.iter().map(|line| {
                            div()
                                .py(px(5.))
                                .border_b_1()
                                .border_color(t.line)
                                .child(text(line.clone(), 13., t.t2))
                        })),
                )
                .child(
                    div()
                        .flex_rtl()
                        .justify_end()
                        .gap(px(10.))
                        .child(button(&t, "copy", "save", "Copy", Look::Quiet).on_press(
                            cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copy.clone(),
                                ));
                            }),
                        ))
                        .child(button(&t, "no", "check", "Close", Look::Main).on_press(
                            cx.listener(|this, _, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            }),
                        )),
                );
        self.sheet(t.line, content, "found-sheet")
    }

    fn first_run(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let line = |name: &'static str, words: &'static str| {
            div()
                .flex_rtl()
                .items_center()
                .gap(px(12.))
                .child(tile(name, 34., t.well, t.acct))
                .child(text(words, 14., t.t2).flex_1().min_w_0())
        };
        let ticked = self.ticked;
        let content = div()
            .flex_rtl()
            .flex_col()
            .gap(px(14.))
            .child(tile("alert", 52., t.badbg, t.bad))
            .child(strong("Conn can slow, freeze or crash this PC", 25., t.t1))
            .child(line(
                "disk",
                "Unsaved work can be lost. Save it before you change a control.",
            ))
            .child(line(
                "gauge",
                "Conn does not overclock. It moves what the PC already has.",
            ))
            .child(line(
                "undo",
                "ALL OFF, or Ctrl+Alt+0, puts everything back.",
            ))
            .child(line(
                "shield",
                "Windows, security software and anti-cheat are never changed.",
            ))
            .child(
                div()
                    .id("understand")
                    .flex_rtl()
                    .items_center()
                    .gap(px(12.))
                    .h(px(44.))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_rtl()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(if ticked { t.acc } else { t.t3 })
                            .when(ticked, |el| {
                                el.bg(t.acc).child(icon("check", 16., t.accink))
                            }),
                    )
                    .child(strong("I understand", 15., t.t1))
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.ticked = !this.ticked;
                        cx.notify();
                    })),
            )
            .child(
                div().flex_rtl().justify_end().child(
                    button(&t, "continue", "check", "Continue", Look::Main)
                        .when(!ticked, |el| el.opacity(0.4))
                        .on_press(cx.listener(|this, _, _, cx| {
                            if this.ticked {
                                this.accept();
                                cx.notify();
                            }
                        })),
                ),
            );
        self.sheet(t.bad, content, "first-run")
    }
}

impl Render for Conn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.strips_changed) {
            self.apply_strips(cx);
        }
        // A dialog that opens takes the keys from the button that opened it, so
        // that Enter answers the dialog.
        if self.dialog.is_some()
            && window.focused(cx).is_some_and(|f| f != self.focus)
            && !self.dialog_focus.contains_focused(window, cx)
        {
            window.focus(&self.focus, cx);
        }
        self.gliding = !self.settings.still
            && window.is_window_active()
            && matches!(
                self.page,
                Page::Overview | Page::Controls | Page::Performance
            );
        if std::mem::take(&mut self.backdrop_changed) {
            self.frosted = !self.settings.no_glass && glass_possible();
            window.set_background_appearance(if self.frosted {
                gpui::WindowBackgroundAppearance::Blurred
            } else {
                gpui::WindowBackgroundAppearance::Opaque
            });
        }
        let t = self.theme;
        let body = match self.page {
            Page::Overview => self.overview(window.viewport_size().height, cx),
            Page::Controls => self.controls(window.viewport_size().width, cx),
            Page::Processes => self.processes(cx),
            Page::Safety => self.safety(cx),
            Page::Performance => self.performance(cx),
            Page::Services => self.services_page(cx),
            Page::Startup => self.startup_page(cx),
            Page::Network => self.network_page(cx),
            Page::History => self.history_page(cx),
            Page::Settings => self.settings_page(cx),
        };
        let page = self.page.name();
        div()
            .relative()
            .size_full()
            .when(lang::right_to_left(), |el| el.text_right())
            .font_family(font_of(&self.settings))
            .font_weight(FontWeight::NORMAL)
            .text_color(t.t1)
            .flex()
            .flex_col()
            .bg(if self.frosted {
                t.tint
            } else {
                gpui::rgb(t.bg)
            })
            .track_focus(&self.focus)
            .child(self.text_input(cx))
            .on_key_down(cx.listener(|this, event, window, cx| {
                this.key(event, window, cx);
                cx.notify();
            }))
            // Holding Ctrl stops the process list so a row can be clicked.
            .on_modifiers_changed(cx.listener(
                |this, event: &gpui::ModifiersChangedEvent, _, cx| {
                    let ctrl = event.modifiers.control;
                    if this.page == Page::Processes && ctrl && this.frozen.is_none() {
                        this.freeze(true);
                        this.holding = true;
                        cx.notify();
                    } else if !ctrl && this.holding {
                        this.holding = false;
                        this.freeze(false);
                        cx.notify();
                    }
                },
            ))
            .child(self.title_bar(window.is_maximized()))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .relative()
                            .flex_rtl()
                            .size_full()
                            .gap(px(18.))
                            .px(px(18.))
                            .pb(px(18.))
                            .when(self.settings.nav_top, |el| el.flex_col().gap(px(12.)))
                            .child(if self.settings.nav_top {
                                self.top_bar(cx).into_any_element()
                            } else {
                                self.rail(window.viewport_size().height, cx)
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .flex_rtl()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .h_full()
                                    .gap(px(14.))
                                    .child(self.header(cx))
                                    .children(self.bar(cx))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_h_0()
                                            .relative()
                                            .child(body)
                                            .with_animation(page, theme::enter(360), |el, d| {
                                                el.opacity(d).top(px((1.0 - d) * 12.))
                                            }),
                                    )
                                    // Overview shows the readings itself, in large.
                                    .when(
                                        !self.settings.no_status && self.page != Page::Overview,
                                        |el| el.child(self.status_bar()),
                                    ),
                            ),
                    )
                    .children(self.overlay(cx)),
            )
    }
}

/// Windows can blur behind the window.
fn glass_possible() -> bool {
    #[cfg(windows)]
    {
        crate::sys::transparency_on()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// The font the settings name.
pub fn font_of(settings: &Settings) -> &'static str {
    match settings.font.as_str() {
        "Segoe UI" => "Segoe UI",
        _ => "Figtree",
    }
}

/// Where the window was last time, if that is still on a screen.
fn remembered(cx: &App) -> Option<Bounds<gpui::Pixels>> {
    let settings = std::fs::read_to_string(saved::settings_file()).ok()?;
    let parts: Vec<f32> = Settings::from_text(&settings)
        .bounds
        .split(',')
        .filter_map(|p| p.parse().ok())
        .collect();
    let [x, y, width, height] = parts[..] else {
        return None;
    };
    let bounds = Bounds {
        origin: gpui::point(px(x), px(y)),
        size: size(px(width.max(1100.)), px(height.max(620.))),
    };
    // The title bar must be reachable.
    let grip = bounds.origin + gpui::point(bounds.size.width / 2., px(10.));
    cx.displays()
        .iter()
        .any(|d| d.bounds().contains(&grip))
        .then_some(bounds)
}

/// Add one line to Conn's log, which is started afresh past 1 MB.
fn keep_log(line: &str) {
    use std::io::Write;
    let folder = conn_core::journal::data_dir();
    let file = folder.join("conn.log");
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::rename(&file, folder.join("conn.old.log"));
    }
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let when = conn_core::when::iso(seconds, conn_core::when::local_offset());
    let opened = std::fs::create_dir_all(&folder).and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
    });
    // A log that cannot be written is only a missing log.
    if let Ok(mut out) = opened {
        let _ = writeln!(out, "{when} {line}");
    }
}

pub fn run(options: Options) {
    let app = gpui_platform::application().with_assets(Assets);
    app.run(move |cx: &mut App| {
        if let Err(e) = cx
            .text_system()
            .add_fonts(FONTS.iter().map(|f| Cow::Borrowed(*f)).collect())
        {
            eprintln!("The built in font did not load: {e}");
        }
        let (events, mut inbox) = futures::channel::mpsc::unbounded();
        #[cfg(windows)]
        if options.shot.is_none() {
            crate::tray::start(events.clone());
            cx.on_app_quit(|_| {
                crate::tray::remove();
                std::future::ready(())
            })
            .detach();
        }
        let commands = worker::start(options.demo, events);
        // Smaller screens, or large Windows text scaling, get a smaller window.
        let room = cx
            .primary_display()
            .map_or(size(px(1440.), px(900.)), |d| d.bounds().size);
        let wanted = size(
            px(1440.).min(room.width * 0.96),
            px(900.).min(room.height * 0.92),
        );
        let bounds = remembered(cx).unwrap_or_else(|| Bounds::centered(None, wanted, cx));
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1100.), px(620.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Conn".into()),
                    appears_transparent: true,
                    ..TitlebarOptions::default()
                }),
                ..WindowOptions::default()
            },
            {
                let options = options.clone();
                move |window, cx| {
                    let view = cx.new(|cx| Conn::new(&options, commands, cx));
                    view.update(cx, |this, cx| {
                        window.focus(&this.focus, cx);
                        // The Windows setting may have changed while Conn was away.
                        cx.observe_window_activation(window, |this, window, cx| {
                            if window.is_window_active() {
                                this.backdrop_changed = true;
                                cx.notify();
                            }
                        })
                        .detach();
                        cx.observe_window_bounds(window, |this, window, _| {
                            if !window.is_maximized() && !this.demo {
                                let b = window.bounds();
                                this.bounds_now = Some(format!(
                                    "{:.0},{:.0},{:.0},{:.0}",
                                    f32::from(b.origin.x),
                                    f32::from(b.origin.y),
                                    f32::from(b.size.width),
                                    f32::from(b.size.height)
                                ));
                            }
                        })
                        .detach();
                        if options.show.as_deref() == Some("mini") {
                            this.open_mini(cx);
                        }
                    });
                    view
                }
            },
        );
        cx.spawn(async move |cx| {
            let window = match opened.await {
                Ok(window) => window,
                Err(e) => {
                    eprintln!("Conn could not open its window: {e}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            // Closing the main window ends Conn; closing the monitor does not.
            let main = window.window_id();
            cx.update(|cx| {
                cx.on_window_closed(move |cx, closed| {
                    if closed == main {
                        cx.quit();
                    }
                })
                .detach();
            });
            #[cfg(windows)]
            {
                let ready = window.update(cx, |this, window, cx| {
                    let view = cx.weak_entity();
                    window.on_window_should_close(cx, move |_, cx| {
                        let stay = view
                            .read_with(cx, |this, _| {
                                this.settings.close_to_tray
                                    && (!this.settings.tray_hidden || this.settings.hotkey)
                            })
                            .unwrap_or(false);
                        if stay {
                            crate::sys::hide_window();
                        }
                        !stay
                    });
                    if this.settings.on_top {
                        crate::sys::set_on_top(true);
                    }
                    if this.settings.no_window_motion {
                        crate::sys::set_window_motion(false);
                    }
                    if this.settings.tray_hidden {
                        crate::tray::visible(false);
                    }
                    if options.hidden {
                        crate::sys::hide_window();
                    }
                });
                if ready.is_err() {
                    return;
                }
            }
            while let Some(event) = inbox.next().await {
                let taken = window.update(cx, |this, _, cx| {
                    // A pulse only moves the live graphs. In front, the frame
                    // timer draws them; on a page without one, nothing moves.
                    let pulse = matches!(event, Event::Pulse { .. });
                    this.take(event, cx);
                    let live = matches!(
                        this.page,
                        Page::Overview | Page::Controls | Page::Performance
                    ) || this.mini.is_some()
                        || !this.strips.is_empty();
                    if !pulse || (live && (!this.gliding || this.unseen)) {
                        this.redraw(cx);
                    }
                });
                if taken.is_err() {
                    break;
                }
            }
        })
        .detach();

        #[cfg(windows)]
        if let Some(path) = options.shot.clone() {
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(7)).await;
                if let Err(e) = crate::sys::capture_window(&path) {
                    eprintln!("No picture: {e}");
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        }
        cx.activate(true);
    });
}

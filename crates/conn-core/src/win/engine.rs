//! Puts the wanted limits on running programs, and takes them off again.
//!
//! Every old value is saved to the journal before the first change.

use std::collections::hash_map::Entry as Entry_;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::windows::io::{AsHandle, OwnedHandle};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use conn_power::job::Job;
use conn_power::restore::{Entry, RestoreList};
use conn_power::{apps, nvapi, nvml, process};

use crate::journal::{Journal, Original};
use crate::limits::{GPU_CLASSES, GPU_NORMAL, GPU_PRIORITIES, Limits, NORMAL};
use crate::plan;
use crate::power::{CardClock, CardPower, lowered};
use crate::sample::App;
use crate::win::throttle::{self, Throttle, Want};

/// The key for the limits that reach every other app.
pub const OTHERS: &str = "*others";

struct Held {
    handle: OwnedHandle,
    applied: Limits,
    original: Original,
    /// What Conn itself has set, so it knows what to set back.
    set_priority: bool,
    set_cores: bool,
    set_efficiency: bool,
    /// The share of a RAM cap last put on this process.
    /// The most and the least memory Windows was last told to keep.
    ram_share: (Option<u64>, Option<u64>),
    /// Windows refused to put it under the app's shared limit.
    outside_job: bool,
}

/// Seconds a limit may be missed before Conn says so or tries another way.
const PATIENCE: u32 = 5;

/// What Conn has found out about one app's limits.
#[derive(Default)]
struct Trouble {
    /// A CPU percentage does not reach it, so cores stand in.
    use_cores: bool,
    cpu_over: u32,
    ram_over: u32,
}

/// The job of one app. It is never shared, so a limit can always be changed
/// or lifted for one app without touching another.
struct AppJob {
    job: Job,
    name: String,
    applied: Limits,
}

pub struct Engine {
    journal: PathBuf,
    restore: RestoreList,
    jobs: HashMap<String, AppJob>,
    held: HashMap<u32, Held>,
    /// Programs already inside their job: id and start time. Windows never
    /// lets a program leave, so this outlives ALL OFF.
    members: HashSet<(u32, u64)>,
    /// Programs Windows would not let into Conn's job, because they are
    /// already walled into one of their own.
    walled: HashSet<(u32, u64)>,
    cores: usize,
    trouble: HashMap<String, Trouble>,
    /// Per app, what is not as asked, in words.
    notes: BTreeMap<String, Vec<String>>,
    frame_caps: HashMap<String, Cap>,
    /// Single processes suspended or re-prioritised from their details.
    manual: Manual,
    /// The graphics power limit to go back to, while Conn holds a lower one.
    power_before: Option<u32>,
    /// The graphics clock offset to go back to, while Conn holds a lower one.
    clock_before: Option<i32>,
    cpu_before: Option<(u128, u32, u32)>,
    /// Pauses the apps under a graphics limit.
    throttle: Throttle,
    /// Per limited app: the limit, the pause in milliseconds that holds it, and
    /// when that was last worked out.
    holds: HashMap<String, (u32, f32, Instant)>,
    /// The power plan that was on before Conn switched.
    plan_before: Option<u128>,
    /// What an earlier run of Conn changed and nothing has put back.
    left: Journal,
}

impl Held {
    /// What to put back. The graphics limit resumes what it paused itself, so
    /// resuming again would lift a pause you set on that one process.
    fn to_undo(&self) -> Original {
        let mut original = self.original.clone();
        original.paused &= self.applied.paused;
        original
    }
}

type Manual = HashMap<u32, (OwnedHandle, Original)>;

/// A frame cap Conn wrote.
struct Cap {
    fps: u32,
    /// How to undo it.
    entry: Option<Entry>,
    error: Option<String>,
    /// The app's processes from before, which do not have it yet.
    running: HashSet<u32>,
}

impl Engine {
    pub fn new(journal: PathBuf) -> Self {
        // Needed for High GPU priority; without administrator it does nothing.
        let _ = process::enable_priority_privilege();
        let mut left = Journal::load(&journal).unwrap_or_default();
        // A pause loop that Conn never got to end: its pauses are lifted.
        for program in &mut left.programs {
            if std::mem::take(&mut program.burst)
                && !program.paused
                && let Ok(handle) = apps::open(program.pid)
                && apps::started_at(handle.as_handle()) == Some(program.started)
            {
                let _ = process::set_paused(handle.as_handle(), false);
            }
        }
        Self {
            journal,
            restore: RestoreList::default_location(),
            jobs: HashMap::new(),
            held: HashMap::new(),
            members: HashSet::new(),
            walled: HashSet::new(),
            cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
            trouble: HashMap::new(),
            notes: BTreeMap::new(),
            frame_caps: HashMap::new(),
            manual: HashMap::new(),
            power_before: left.gpu_power.take(),
            clock_before: left.gpu_clock.take(),
            cpu_before: left.cpu_max.take(),
            throttle: Throttle::default(),
            holds: HashMap::new(),
            plan_before: left.plan.take(),
            left,
        }
    }

    /// Whether an earlier run left limits on, for ALL OFF to remove.
    pub fn has_left(&self) -> bool {
        !self.left.is_empty()
            || self.power_before.is_some()
            || self.clock_before.is_some()
            || self.cpu_before.is_some()
            || self.plan_before.is_some()
            || has_saved_caps()
    }

    /// Switch the power plan, remembering the first one.
    pub fn set_power_plan(&mut self, id: u128) -> Result<(), String> {
        let before = crate::win::power::active();
        crate::win::power::set(id)?;
        self.plan_before = self.plan_before.or(before);
        let mut failed = Vec::new();
        self.save(&mut failed);
        failed.into_iter().next().map_or(Ok(()), Err)
    }

    fn save(&self, failed: &mut Vec<String>) {
        save_journal(self, failed);
    }

    /// Bring every program in line with `wanted`. Returns what Windows refused.
    ///
    /// `wanted` maps an app key to its limits. The [`OTHERS`] entry covers each
    /// changeable app that is not in the map and not in `chosen`.
    pub fn sync(
        &mut self,
        running: &[App],
        wanted: &BTreeMap<String, Limits>,
        chosen: &[String],
    ) -> Vec<String> {
        let mut failed = Vec::new();
        let others = wanted.get(OTHERS);
        let mut apps_wanted: HashMap<&str, (&App, Limits)> = HashMap::new();
        for app in running {
            if app.kind.locked() {
                continue;
            }
            let limits = match wanted.get(&app.key) {
                Some(own) => Some(own),
                None if chosen.contains(&app.key) => None,
                None => others,
            };
            let limits = limits.cloned().unwrap_or_default().with_stops();
            if !limits.is_neutral() {
                apps_wanted.insert(app.key.as_str(), (app, limits));
            }
        }
        let target: HashMap<u32, (&App, &Limits)> = apps_wanted
            .values()
            .flat_map(|(app, limits)| app.procs.iter().map(move |p| (p.pid, (*app, limits))))
            .collect();

        // Programs that left the target go back to how they were.
        let leaving: Vec<u32> = self
            .held
            .keys()
            .filter(|pid| !target.contains_key(pid))
            .copied()
            .collect();
        self.throttle.free(&leaving);
        for pid in leaving {
            if let Some(held) = self.held.remove(&pid) {
                put_back(held.handle.as_handle(), &held.to_undo(), &mut failed);
            }
        }

        // A job whose app wants nothing any more is lifted.
        for (key, app_job) in &mut self.jobs {
            if apps_wanted.contains_key(key.as_str()) {
                continue;
            }
            let now = Limits::default();
            if app_job.applied != now {
                set_job(&app_job.job, &app_job.applied, &now, key, &mut failed);
                app_job.applied = now;
            }
        }

        self.trouble
            .retain(|key, _| apps_wanted.contains_key(key.as_str()));
        let mut notes = BTreeMap::new();
        for (app, limits) in apps_wanted.values() {
            let found = self.apply_app(app, limits, &mut failed);
            if !found.is_empty() {
                notes.insert(app.key.clone(), found);
            }
        }
        self.notes = notes;

        self.hold_graphics(&apps_wanted);
        self.sync_frame_caps(running, wanted, &mut failed);
        self.save(&mut failed);
        failed.sort();
        failed.dedup();
        failed
    }

    /// Work out how long each app under a graphics limit pauses, from what it
    /// used of the card since the last time.
    fn hold_graphics(&mut self, apps: &HashMap<&str, (&App, Limits)>) {
        let run = throttle::RUN.as_secs_f32() * 1000.0;
        let mut wanted = HashMap::new();
        for (key, (app, limits)) in apps {
            let cap = limits.gpu_cap.filter(|_| !limits.paused);
            let down = limits.download.filter(|_| !limits.paused);
            if cap.is_none() && down.is_none() {
                continue;
            }
            let mut off = Duration::ZERO;
            if let Some(cap) = cap {
                // A first guess, as if it filled the card while running.
                let first = run * (100.0 / cap as f32 - 1.0);
                let hold =
                    self.holds
                        .entry((*key).to_owned())
                        .or_insert((cap, first, Instant::now()));
                if hold.0 != cap {
                    *hold = (cap, first, Instant::now());
                } else if let Some(pause) = self.throttle.pause(key) {
                    hold.1 = pause.as_secs_f32() * 1000.0;
                } else if let Some(used) = app.gpu
                    && hold.2.elapsed() >= Duration::from_millis(900)
                {
                    hold.1 = plan::next_pause(hold.1, used, cap as f32, run);
                    hold.2 = Instant::now();
                }
                off = Duration::from_secs_f32(hold.1 / 1000.0);
            }
            let members = app
                .procs
                .iter()
                .filter_map(|p| {
                    let handle = self.held.get(&p.pid)?.handle.try_clone().ok()?;
                    Some((p.pid, handle))
                })
                .collect();
            let want = Want {
                members,
                off,
                cap,
                down,
            };
            wanted.insert((*key).to_owned(), want);
        }
        self.holds.retain(|key, _| {
            apps.get(key.as_str())
                .is_some_and(|a| a.1.gpu_cap.is_some())
        });
        self.throttle.set(wanted);
    }

    /// Per app, what Windows is not doing that was asked of it.
    pub fn notes(&self) -> &BTreeMap<String, Vec<String>> {
        &self.notes
    }

    /// Put one app's limits on all its processes and say what did not take.
    fn apply_app(&mut self, app: &App, limits: &Limits, failed: &mut Vec<String>) -> Vec<String> {
        let mut notes = Vec::new();
        let mut closed = 0;
        for proc in &app.procs {
            if self.held.contains_key(&proc.pid) {
                continue;
            }
            let Ok(handle) = apps::open(proc.pid) else {
                closed += 1;
                continue;
            };
            let started = apps::started_at(handle.as_handle()).unwrap_or(0);
            // What an earlier run saved is how the program was before Conn.
            let found = self
                .left
                .programs
                .iter()
                .position(|o| o.pid == proc.pid && o.started == started);
            let original = match found {
                Some(at) => self.left.programs.remove(at),
                None => Original {
                    pid: proc.pid,
                    started,
                    ..Original::default()
                },
            };
            self.held.insert(
                proc.pid,
                Held {
                    handle,
                    applied: Limits {
                        paused: original.paused,
                        ..Limits::default()
                    },
                    set_priority: original.class.is_some(),
                    set_cores: original.affinity.is_some(),
                    set_efficiency: original.efficiency.is_some(),
                    original,
                    ram_share: (None, None),
                    outside_job: false,
                },
            );
        }
        if closed > 0 {
            notes.push(format!(
                "Windows refuses access to {closed} of {} processes, so nothing applies to them. Run Conn as administrator; a protected program still refuses.",
                app.procs.len()
            ));
        }

        if limits.needs_job() && !self.jobs.contains_key(&app.key) {
            // A job from an earlier run would add its limits to the new ones.
            self.left.jobs.retain(|name| {
                let same = name.splitn(3, '-').nth(2) == Some(app.key.as_str());
                if same && let Ok(old) = Job::open(name) {
                    failed.extend(old.release_all());
                }
                !same
            });
            let name = format!("Local\\Conn-{}-{}", std::process::id(), app.key);
            match Job::create(Some(&name)) {
                Ok(job) => {
                    self.jobs.insert(
                        app.key.clone(),
                        AppJob {
                            job,
                            name,
                            applied: Limits::default(),
                        },
                    );
                }
                Err(e) => failed.push(format!("{}: {}", app.name, e.message())),
            }
        }

        let trouble = self.trouble.entry(app.key.clone()).or_default();
        // Put each process under the shared limits. The ones in no job go
        // first: a job that joins an empty job of Conn's would pull it, and
        // every program added later, under its own restrictions.
        let mut order: Vec<(bool, u32)> = app
            .procs
            .iter()
            .filter_map(|p| {
                let held = self.held.get(&p.pid)?;
                Some((Job::holds_any(held.handle.as_handle()), p.pid))
            })
            .collect();
        order.sort_unstable();
        let mut outside = 0;
        for (_, pid) in order {
            let Some(held) = self.held.get_mut(&pid) else {
                continue;
            };
            let who = (pid, held.original.started);
            if let Some(app_job) = self.jobs.get(&app.key)
                && limits.needs_job()
                && !self.members.contains(&who)
                && !self.walled.contains(&who)
            {
                if app_job.job.assign(held.handle.as_handle()).is_ok() {
                    app_job.job.keep_in(pid);
                    self.members.insert(who);
                } else {
                    self.walled.insert(who);
                }
            }
            held.outside_job = self.walled.contains(&who);
            outside += u32::from(held.outside_job);
        }
        if outside > 0 && limits.cpu < 100 {
            trouble.use_cores = true;
        }

        // A job that does not reach the whole app must not cap CPU as well as
        // the cores that stand in for it.
        if let Some(app_job) = self.jobs.get_mut(&app.key) {
            let mut wanted = limits.clone();
            if trouble.use_cores {
                wanted.cpu = 100;
            }
            set_job(&app_job.job, &app_job.applied, &wanted, &app.name, failed);
            app_job.applied = wanted;
        }

        let stand_in = (limits.cpu < 100 && trouble.use_cores).then(|| {
            let mask = crate::plan::cores_for(limits.cpu, self.cores);
            match mask & limits.cores {
                // The chosen cores and the stand-in ones do not overlap.
                0 => mask,
                both => both,
            }
        });
        let shares = limits.ram_loaded.map(|cap| {
            let used: Vec<u64> = app.procs.iter().map(|p| p.ram).collect();
            crate::plan::shares(cap, &used)
        });
        let floors = limits.ram_keep.map(|keep| {
            let used: Vec<u64> = app.procs.iter().map(|p| p.ram).collect();
            crate::plan::shares(keep, &used)
        });
        if shares.is_some() || floors.is_some() {
            let _ = process::enable_working_set_privilege();
        }

        for (index, proc) in app.procs.iter().enumerate() {
            let Some(held) = self.held.get_mut(&proc.pid) else {
                continue;
            };
            let share = shares.as_ref().map(|s| s[index]);
            record(held.handle.as_handle(), limits, &mut held.original);
            if stand_in.is_some() && held.original.affinity.is_none() {
                held.original.affinity =
                    apps::affinity(held.handle.as_handle()).map(|(own, _)| own as u64);
            }
            if share.is_some() || floors.is_some() {
                held.original.ram_loaded = true;
            }
        }
        // Saved before any change, so a crash can still be undone.
        self.save(failed);

        let mut refused: BTreeMap<&str, u32> = BTreeMap::new();
        for (index, proc) in app.procs.iter().enumerate() {
            let Some(held) = self.held.get_mut(&proc.pid) else {
                continue;
            };
            if held.applied != *limits {
                apply(
                    held.handle.as_handle(),
                    &held.applied,
                    limits,
                    &held.original,
                    &app.name,
                    failed,
                );
                held.applied = limits.clone();
            }
            enforce(
                held,
                limits,
                stand_in,
                (
                    shares.as_ref().map(|s| s[index]),
                    floors.as_ref().map(|s| s[index]),
                ),
                &mut refused,
            );
        }
        for (what, count) in refused {
            notes.push(format!(
                "Windows refused the {what} for {count} of {} processes.",
                app.procs.len()
            ));
        }

        // Look at what the app really does, whatever Windows answered.
        let trouble = self.trouble.entry(app.key.clone()).or_default();
        if limits.cpu < 100 {
            let allowed = match stand_in {
                Some(mask) => mask.count_ones() as f32 / self.cores as f32 * 100.0,
                None => limits.cpu as f32,
            };
            trouble.cpu_over = if app.cpu > allowed + 8.0 {
                trouble.cpu_over + 1
            } else {
                0
            };
            if trouble.cpu_over >= PATIENCE && !trouble.use_cores {
                trouble.use_cores = true;
                trouble.cpu_over = 0;
            }
            if let Some(mask) = stand_in {
                notes.push(format!(
                    "Windows will not hold this app to a CPU percentage (it walls off its own processes), so Conn holds it to {} of {} cores instead, about {:.0}%.",
                    mask.count_ones(),
                    self.cores,
                    allowed
                ));
            }
            if trouble.cpu_over >= PATIENCE {
                notes.push(format!(
                    "The CPU limit is not holding: it uses {:.0}%.",
                    app.cpu
                ));
            }
        }
        if let Some(cap) = limits.ram_loaded {
            trouble.ram_over = if app.ram > cap + cap / 4 {
                trouble.ram_over + 1
            } else {
                0
            };
            if trouble.ram_over >= PATIENCE {
                notes.push(format!(
                    "Windows is not holding the RAM cap: it still has {} MB in RAM.",
                    app.ram / (1024 * 1024)
                ));
            }
        }
        if outside > 0 && limits.ram_total.is_some() {
            notes.push(format!(
                "The RAM total cap cannot reach {outside} of {} processes.",
                app.procs.len()
            ));
        }
        if outside > 0 && limits.upload.is_some() {
            notes.push(format!(
                "The upload cap cannot reach {outside} of {} processes.",
                app.procs.len()
            ));
        }
        if limits.download.is_some()
            && let Some(e) = self.throttle.trace_error()
        {
            notes.push(format!("The download cap is not holding: {e}."));
        }
        notes
    }

    fn sync_frame_caps(
        &mut self,
        running: &[App],
        wanted: &BTreeMap<String, Limits>,
        failed: &mut Vec<String>,
    ) {
        let now: HashMap<&str, u32> = wanted
            .iter()
            .filter_map(|(k, l)| Some((k.as_str(), l.fps?)))
            .collect();
        let gone: Vec<String> = self
            .frame_caps
            .keys()
            .filter(|k| !now.contains_key(k.as_str()))
            .cloned()
            .collect();
        for key in gone {
            let Some(cap) = self.frame_caps.remove(&key) else {
                continue;
            };
            let Some(entry) = cap.entry else {
                continue;
            };
            match self.restore.undo(&entry) {
                Ok(()) => {
                    let _ = self.restore.remove(&entry);
                }
                Err(e) => failed.push(format!("{key}: frame cap not removed, {e}")),
            }
        }
        for (key, fps) in now {
            if self.frame_caps.get(key).is_some_and(|c| c.fps == fps) {
                continue;
            }
            let Some(app) = running.iter().find(|a| a.key == key) else {
                continue;
            };
            let before = self.frame_caps.get(key).and_then(|c| c.entry.clone());
            let written = self.write_frame_cap(key, fps, before);
            if let Err(e) = &written.1 {
                failed.push(format!("{}: frame cap refused, {e}", app.name));
            }
            // Remembered even when it fails, so it is not retried every second.
            let cap = Cap {
                fps,
                entry: written.0,
                error: written.1.err(),
                running: app.procs.iter().map(|p| p.pid).collect(),
            };
            self.frame_caps.insert(key.to_owned(), cap);
        }
    }

    /// Write one program's frame cap and read it back. The restore list is
    /// written first. `entry` is how to undo a cap already on it.
    fn write_frame_cap(
        &self,
        exe: &str,
        fps: u32,
        entry: Option<Entry>,
    ) -> (Option<Entry>, Result<(), String>) {
        let profile = profile_name(exe);
        let entry = match entry {
            Some(entry) => entry,
            None => match nvapi::existing(&profile, exe) {
                Ok(Some(had)) => Entry::FrameCapSetting {
                    exe: exe.to_owned(),
                    before: had.fps,
                },
                Ok(None) => Entry::FrameCapProfile(profile.clone()),
                Err(e) => return (None, Err(e.to_string())),
            },
        };
        if let Err(e) = self.restore.add(entry.clone()) {
            return (None, Err(format!("cannot save the restore list, {e}")));
        }
        let written = match &entry {
            Entry::FrameCapSetting { .. } => nvapi::set_cap_in_existing(exe, fps),
            Entry::FrameCapProfile(_) => nvapi::set_frame_cap(&profile, exe, fps),
        };
        let checked = written.map_err(|e| e.to_string()).and_then(|()| {
            (nvapi::stored_cap(exe) == Some(fps.min(1023)))
                .then_some(())
                .ok_or_else(|| "NVIDIA did not keep the setting".to_owned())
        });
        (Some(entry), checked)
    }

    /// For each app with a graphics limit: whether it took, in words.
    pub fn gpu_status(
        &self,
        running: &[App],
        wanted: &BTreeMap<String, Limits>,
    ) -> BTreeMap<String, Vec<(bool, String)>> {
        let mut status = BTreeMap::new();
        for (key, limits) in wanted {
            let Some(app) = running.iter().find(|a| a.key == *key) else {
                continue;
            };
            let mut lines = Vec::new();
            if limits.gpu != GPU_NORMAL {
                let level = GPU_PRIORITIES[limits.gpu];
                let confirmed = app
                    .procs
                    .iter()
                    .filter_map(|p| self.held.get(&p.pid))
                    .filter(|h| {
                        apps::gpu_class(h.handle.as_handle()) == Some(GPU_CLASSES[limits.gpu])
                    })
                    .count();
                lines.push(match confirmed {
                    0 => (
                        false,
                        format!(
                            "GPU priority {level} did not take. Windows refused it; try Run as \
                             administrator."
                        ),
                    ),
                    n => (
                        true,
                        format!(
                            "GPU priority {level}: Windows confirms it on {n} of {} processes. It \
                             only matters while the card is full.",
                            app.procs.len()
                        ),
                    ),
                });
            }
            if let Some(cap) = limits.gpu_cap
                && let Some(&(_, pause, _)) = self.holds.get(key)
            {
                let used = app.gpu.map_or_else(
                    || "Windows does not report what it uses".to_owned(),
                    |g| format!("it uses {g:.0}% of the card now"),
                );
                let held = app.gpu.is_none_or(|g| g <= cap as f32 + 10.0);
                lines.push((
                    held,
                    format!("GPU limit {cap}%: {used}. Paused {pause:.0} ms at a time."),
                ));
            }
            if let Some(down) = limits.download
                && let Some(pause) = self.throttle.download_pause(key)
            {
                lines.push((
                    true,
                    format!(
                        "Download cap {} KB/s, approximate. Paused {:.0} ms at a time.",
                        down / 1024,
                        pause.as_secs_f32() * 1000.0
                    ),
                ));
            }
            if let Some(cap) = self.frame_caps.get(key) {
                let fps = cap.fps;
                lines.push(match &cap.error {
                    Some(e) => (false, format!("Frame cap did not take: {e}.")),
                    None if app.procs.iter().any(|p| cap.running.contains(&p.pid)) => (
                        false,
                        format!(
                            "Frame cap {fps} is saved in NVIDIA's settings. Restart {} to apply it.",
                            app.name
                        ),
                    ),
                    None => (
                        true,
                        format!("Frame cap {fps}: in force, {} started after it was set.", app.name),
                    ),
                });
            }
            if !lines.is_empty() {
                status.insert(key.clone(), lines);
            }
        }
        status
    }

    /// ALL OFF: every changed value goes back.
    pub fn release_all(&mut self) -> Vec<String> {
        let mut failed = Vec::new();
        self.throttle.clear();
        self.holds.clear();
        for app_job in self.jobs.values_mut() {
            failed.extend(app_job.job.release_all());
            app_job.applied = Limits::default();
        }
        for (_, held) in self.held.drain() {
            put_back(held.handle.as_handle(), &held.to_undo(), &mut failed);
        }
        self.frame_caps.clear();
        self.trouble.clear();
        self.notes.clear();
        for (_, (handle, original)) in self.manual.drain() {
            put_back(handle.as_handle(), &original, &mut failed);
        }
        failed.extend(restore_from(
            &std::mem::take(&mut self.left),
            &HashMap::new(),
        ));
        if let Some(before) = self.plan_before.take()
            && let Err(e) = crate::win::power::set(before)
        {
            failed.push(format!("power plan not put back, {e}"));
        }
        if let Some(before) = self.power_before.take()
            && let Err(e) = nvml::restore(before)
        {
            failed.push(e);
        }
        if let Some(before) = self.clock_before.take()
            && let Err(e) = nvapi::set_clock_offset(before)
        {
            failed.push(format!("graphics clock not put back, {e}"));
        }
        if let Some((plan, plugged, battery)) = self.cpu_before.take()
            && let Err(e) = crate::win::power::set_ceiling(plan, plugged, battery)
        {
            failed.push(e);
        }
        self.save(&mut failed);
        failed
    }

    /// The processor ceiling in force, as a percentage.
    pub fn cpu_ceiling() -> Option<u32> {
        let plan = crate::win::power::active()?;
        crate::win::power::ceiling(plan).map(|(plugged, _)| plugged)
    }

    /// Cap the processor's speed, never below 30 percent. `None` puts back
    /// what was there before.
    pub fn set_cpu_ceiling(&mut self, wanted: Option<u32>) -> Result<(), String> {
        use crate::win::power;
        let mut failed = Vec::new();
        // A ceiling set on one plan is undone before another plan gets one.
        if let Some((plan, plugged, battery)) = self.cpu_before
            && (wanted.is_none() || power::active() != Some(plan))
        {
            power::set_ceiling(plan, plugged, battery)?;
            self.cpu_before = None;
        }
        if let Some(wanted) = wanted {
            let plan = power::active().ok_or("No power plan is active")?;
            let (plugged, battery) =
                power::ceiling(plan).ok_or("This plan has no processor ceiling")?;
            self.cpu_before.get_or_insert((plan, plugged, battery));
            // Written down before the change, so a crash still undoes it.
            self.save(&mut failed);
            let wanted = wanted.clamp(power::LOWEST_CEILING, 100);
            power::set_ceiling(plan, wanted, wanted.min(battery))?;
        }
        self.save(&mut failed);
        failed.into_iter().next().map_or(Ok(()), Err)
    }

    /// How far the graphics card's clock is turned down, if it can be.
    pub fn gpu_clock() -> Option<CardClock> {
        let offset = nvapi::clock_offset().ok().filter(|o| o.least < 0)?;
        Some(CardClock {
            lower: (-offset.now.min(0) / 1000).unsigned_abs(),
            most: (offset.least / 1000).unsigned_abs(),
        })
    }

    /// Slow the graphics card's clock by `mhz` from its own. `None` puts back
    /// what was on before. It is never raised.
    pub fn set_gpu_clock(&mut self, mhz: Option<u32>) -> Result<(), String> {
        let offset = nvapi::clock_offset().map_err(|e| e.to_string())?;
        let mut failed = Vec::new();
        match mhz {
            Some(mhz) => {
                let first = self.clock_before.is_none();
                let before = *self.clock_before.get_or_insert(offset.now);
                // Written down before the change, so a crash still undoes it.
                self.save(&mut failed);
                let khz = lowered(before, offset.least, mhz);
                if let Err(e) = nvapi::set_clock_offset(khz) {
                    if first {
                        self.clock_before = None;
                    }
                    failed.push(format!("NVIDIA refused the clock change, {e}"));
                }
            }
            None => {
                if let Some(before) = self.clock_before.take()
                    && let Err(e) = nvapi::set_clock_offset(before)
                {
                    self.clock_before = Some(before);
                    failed.push(format!("graphics clock not put back, {e}"));
                }
            }
        }
        self.save(&mut failed);
        failed.into_iter().next().map_or(Ok(()), Err)
    }

    /// The graphics card's power limit, if it has one that can be set.
    pub fn gpu_power() -> Option<CardPower> {
        nvml::range().map(|r| CardPower {
            min: r.min,
            default: r.default,
            now: r.now,
        })
    }

    /// Lower the graphics card's power limit, in mW. `None` puts back what
    /// was on before.
    pub fn set_gpu_power(&mut self, wanted: Option<u32>) -> Result<(), String> {
        let range = nvml::range().ok_or("This card has no power limit to set")?;
        let mut failed = Vec::new();
        match wanted {
            Some(wanted) => {
                let first = self.power_before.is_none();
                self.power_before.get_or_insert(range.now);
                // Written down before the change, so a crash still undoes it.
                self.save(&mut failed);
                if let Err(e) = nvml::set(wanted) {
                    if first {
                        self.power_before = None;
                    }
                    failed.push(e);
                }
            }
            None => {
                if let Some(before) = self.power_before.take() {
                    failed.extend(nvml::restore(before).err());
                }
            }
        }
        self.save(&mut failed);
        failed.into_iter().next().map_or(Ok(()), Err)
    }

    /// The processes suspended from their details.
    pub fn suspended(&self) -> Vec<u32> {
        self.manual
            .iter()
            .filter(|(_, (_, o))| o.paused)
            .map(|(pid, _)| *pid)
            .collect()
    }

    /// Change one process, remembering first how it was.
    fn change(
        &mut self,
        pid: u32,
        remember: impl FnOnce(&OwnedHandle, &mut Original),
        apply: impl FnOnce(&OwnedHandle) -> windows::core::Result<()>,
    ) -> Result<(), String> {
        if let Entry_::Vacant(slot) = self.manual.entry(pid) {
            let handle = apps::open(pid).map_err(|e| e.message())?;
            let original = Original {
                pid,
                started: apps::started_at(handle.as_handle()).unwrap_or(0),
                ..Original::default()
            };
            slot.insert((handle, original));
        }
        let Some((handle, original)) = self.manual.get_mut(&pid) else {
            return Ok(());
        };
        remember(handle, original);
        // The journal is written before the change, so it can always be undone.
        let mut failed = Vec::new();
        self.save(&mut failed);
        if let Some(error) = failed.pop() {
            return Err(error);
        }
        match self.manual.get(&pid) {
            Some((handle, _)) => apply(handle).map_err(|e| e.message()),
            None => Ok(()),
        }
    }

    pub fn set_suspended(&mut self, pid: u32, on: bool) -> Result<(), String> {
        self.change(
            pid,
            |_, o| o.paused |= on,
            |h| process::set_paused(h.as_handle(), on),
        )?;
        if !on && let Some((_, original)) = self.manual.get_mut(&pid) {
            original.paused = false;
        }
        Ok(())
    }

    /// Give one process a Windows priority class: 0 is Low and 4 is High.
    /// Realtime is not offered here.
    pub fn set_process_priority(&mut self, pid: u32, level: usize) -> Result<(), String> {
        let level = level.min(4);
        self.change(
            pid,
            |h, o| {
                if o.class.is_none() {
                    o.class = apps::class(h.as_handle());
                }
            },
            |h| apps::set_class(h.as_handle(), level),
        )
    }
}

fn profile_name(key: &str) -> String {
    format!("Conn frame cap {key}")
}

fn save_journal(engine: &Engine, failed: &mut Vec<String>) {
    let left = &engine.left;
    let journal = Journal {
        gpu_power: engine.power_before,
        cpu_max: engine.cpu_before,
        gpu_clock: engine.clock_before,
        plan: engine.plan_before,
        jobs: engine
            .jobs
            .values()
            .filter(|j| j.applied.needs_job())
            .map(|j| j.name.clone())
            .chain(left.jobs.iter().cloned())
            .collect(),
        programs: engine
            .held
            .values()
            .map(|h| h.original.clone())
            .chain(engine.manual.values().map(|(_, o)| o.clone()))
            .chain(left.programs.iter().cloned())
            .collect(),
    };
    if let Err(e) = journal.save(&engine.journal) {
        failed.push(format!("cannot save the restore journal: {e}"));
    }
}

/// Remember the values about to be changed.
fn record(process: std::os::windows::io::BorrowedHandle<'_>, want: &Limits, o: &mut Original) {
    if want.priority != NORMAL && o.class.is_none() {
        o.class = apps::class(process);
    }
    if want.cores != 0 && o.affinity.is_none() {
        o.affinity = apps::affinity(process).map(|(own, _)| own as u64);
    }
    if want.efficiency && o.efficiency.is_none() {
        o.efficiency = Some(apps::efficiency(process));
    }
    if want.disk_low && o.io.is_none() {
        o.io = apps::io_priority(process);
    }
    if want.gpu != GPU_NORMAL && o.gpu.is_none() {
        // A program that never drew has no class yet; normal is what it gets.
        o.gpu = Some(apps::gpu_class(process).unwrap_or(GPU_CLASSES[GPU_NORMAL]));
    }
    o.ram_low |= want.ram_low;
    o.ram_loaded |= want.ram_loaded.is_some() || want.ram_keep.is_some();
    o.paused |= want.paused;
    o.burst |= want.gpu_cap.is_some() || want.download.is_some();
}

fn apply(
    process: std::os::windows::io::BorrowedHandle<'_>,
    old: &Limits,
    new: &Limits,
    original: &Original,
    name: &str,
    failed: &mut Vec<String>,
) {
    // A browser starts and ends processes all the time. One that has exited
    // has nothing left to put back.
    if apps::has_ended(process) {
        return;
    }
    let mut check = |what: &str, r: windows::core::Result<()>| {
        if let Err(e) = r {
            failed.push(format!("{name}: {what} refused, {}", e.message()));
        }
    };
    if old.gpu != new.gpu {
        let class = if new.gpu == GPU_NORMAL {
            original.gpu.unwrap_or(GPU_CLASSES[GPU_NORMAL])
        } else {
            GPU_CLASSES[new.gpu]
        };
        check("GPU priority", apps::set_gpu_class(process, class));
    }
    if old.ram_low != new.ram_low {
        check(
            "RAM priority",
            process::give_up_memory_first(process, new.ram_low),
        );
    }
    if old.disk_low != new.disk_low {
        let level = if new.disk_low {
            apps::IO_LOW
        } else {
            original.io.unwrap_or(apps::IO_NORMAL)
        };
        check("disk priority", apps::set_io_priority(process, level));
    }
    if old.paused != new.paused {
        check("pause", process::set_paused(process, new.paused));
    }
}

/// The settings a program may undo by itself, checked every time and put back.
fn enforce(
    held: &mut Held,
    limits: &Limits,
    stand_in: Option<u64>,
    (share, floor): (Option<u64>, Option<u64>),
    refused: &mut BTreeMap<&str, u32>,
) {
    let handle = held.handle.as_handle();
    let mut check = |what: &'static str, r: windows::core::Result<()>| {
        if r.is_err() {
            *refused.entry(what).or_default() += 1;
        }
        r.is_ok()
    };

    // A browser's own graphics process sets its priority again at times.
    if limits.gpu != GPU_NORMAL
        && apps::gpu_class(handle).is_some_and(|now| now != GPU_CLASSES[limits.gpu])
    {
        check(
            "GPU priority",
            apps::set_gpu_class(handle, GPU_CLASSES[limits.gpu]),
        );
    }

    if limits.priority != NORMAL {
        if apps::class(handle) != Some(limits.priority) {
            held.set_priority |= check("CPU priority", apps::set_class(handle, limits.priority));
        }
    } else if held.set_priority {
        let back = held.original.class.unwrap_or(NORMAL);
        held.set_priority = !check("CPU priority", apps::set_class(handle, back));
    }

    let cores = stand_in.or((limits.cores != 0).then_some(limits.cores));
    let now = apps::affinity(handle).map(|(own, _)| own as u64);
    match cores {
        Some(mask) => {
            if now != Some(mask) {
                held.set_cores |= check("cores", apps::set_affinity(handle, mask as usize));
            }
        }
        None => {
            if held.set_cores
                && let Some(back) = held.original.affinity
            {
                held.set_cores = !check("cores", apps::set_affinity(handle, back as usize));
            }
        }
    }

    if limits.efficiency {
        if !apps::efficiency(handle) {
            held.set_efficiency |= check("efficiency mode", apps::set_efficiency(handle, true));
        }
    } else if held.set_efficiency {
        let back = held.original.efficiency.unwrap_or(false);
        held.set_efficiency = !check("efficiency mode", apps::set_efficiency(handle, back));
    }

    if share.is_none() && floor.is_none() {
        if held.ram_share != (None, None)
            && check("RAM cap", process::release_loaded_memory(handle))
        {
            held.ram_share = (None, None);
        }
        return;
    }
    // Windows is told again only when a share moved by a tenth.
    let moved = |old: Option<u64>, new: Option<u64>| match (old, new) {
        (Some(old), Some(new)) => old.abs_diff(new) > old / 10,
        (None, None) => false,
        _ => true,
    };
    if (moved(held.ram_share.0, share) || moved(held.ram_share.1, floor))
        && check(
            "RAM amount",
            process::set_loaded(handle, floor.map(|f| f as usize), share.map(|s| s as usize)),
        )
    {
        held.ram_share = (share, floor);
    }
}

fn set_job(job: &Job, old: &Limits, new: &Limits, group: &str, failed: &mut Vec<String>) {
    let mut check = |what: &str, r: windows::core::Result<()>| {
        if let Err(e) = r {
            failed.push(format!("{group}: {what} refused, {}", e.message()));
        }
    };
    let cap = |l: &Limits| (l.cpu < 100).then_some(l.cpu);
    if cap(old) != cap(new) {
        check("CPU cap", job.cpu_cap(cap(new)));
    }
    if old.ram_total != new.ram_total {
        check(
            "memory cap",
            job.group_memory_cap(new.ram_total.map(|b| b as usize)),
        );
    }
    if old.upload != new.upload {
        check("upload cap", job.upload_cap(new.upload));
    }
}

fn put_back(
    process: std::os::windows::io::BorrowedHandle<'_>,
    o: &Original,
    failed: &mut Vec<String>,
) {
    let before = failed.len();
    let mut check = |what: &str, r: windows::core::Result<()>| {
        if let Err(e) = r {
            failed.push(format!(
                "program {}: {what} not put back, {}",
                o.pid,
                e.message()
            ));
        }
    };
    if o.paused {
        check("pause", process::set_paused(process, false));
    }
    if let Some(level) = o.class {
        check("priority", apps::set_class(process, level));
    }
    if let Some(class) = o.gpu {
        check("GPU priority", apps::set_gpu_class(process, class));
    }
    if let Some(mask) = o.affinity {
        check("cores", apps::set_affinity(process, mask as usize));
        // Whether or not this Conn chose them as a preference.
        check("core preference", apps::clear_cpu_sets(process));
    }
    if let Some(on) = o.efficiency {
        check("efficiency mode", apps::set_efficiency(process, on));
    }
    if o.ram_low {
        check(
            "RAM priority",
            process::give_up_memory_first(process, false),
        );
    }
    if let Some(level) = o.io {
        check("disk priority", apps::set_io_priority(process, level));
    }
    if o.ram_loaded {
        check("RAM cap", process::release_loaded_memory(process));
    }
    // One that is closing refuses changes a moment before it counts as gone.
    if failed.len() > before {
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(25));
            if apps::has_ended(process) {
                failed.truncate(before);
                return;
            }
        }
    }
}

/// Whether a frame cap is still waiting to be removed.
pub fn has_saved_caps() -> bool {
    RestoreList::default_location()
        .entries()
        .is_ok_and(|e| !e.is_empty())
}

/// Undo what a journal says was changed.
pub fn restore_from(journal: &Journal, jobs: &HashMap<String, Job>) -> Vec<String> {
    let mut failed = Vec::new();
    for name in &journal.jobs {
        let opened;
        let job = match jobs.get(name) {
            Some(job) => Some(job),
            None => {
                opened = Job::open(name).ok();
                opened.as_ref()
            }
        };
        if let Some(job) = job {
            failed.extend(job.release_all());
        }
    }
    for original in &journal.programs {
        // A program that ended needs nothing put back.
        let Ok(handle) = apps::open(original.pid) else {
            continue;
        };
        if apps::started_at(handle.as_handle()) == Some(original.started) {
            put_back(handle.as_handle(), original, &mut failed);
        }
    }
    failed.extend(RestoreList::default_location().restore_all());
    if let Some(before) = journal.gpu_power {
        failed.extend(nvml::restore(before).err());
    }
    if let Some(before) = journal.gpu_clock {
        failed.extend(
            nvapi::set_clock_offset(before)
                .err()
                .map(|e| format!("graphics clock not put back, {e}")),
        );
    }
    if let Some((plan, plugged, battery)) = journal.cpu_max {
        failed.extend(crate::win::power::set_ceiling(plan, plugged, battery).err());
    }
    failed
}

/// End the desktop shell so that it can be started again. Anything else is
/// refused, since this skips the check [`end`] makes.
pub fn end_shell(pid: u32) -> Result<(), String> {
    let handle = apps::open(pid).map_err(|e| e.message())?;
    let name = crate::win::image_name(pid).unwrap_or_default();
    if !name.eq_ignore_ascii_case("explorer.exe") {
        return Err("That is not Windows Explorer.".to_owned());
    }
    process::end(handle.as_handle()).map_err(|e| e.message())
}

/// End one program by id. Its unsaved work is lost.
pub fn end(pid: u32) -> Result<(), String> {
    let handle = apps::open(pid).map_err(|e| e.message())?;
    process::end(handle.as_handle()).map_err(|e| e.message())
}

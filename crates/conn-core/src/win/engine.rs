//! Puts the wanted limits on running programs, and takes them off again.
//!
//! Every old value is saved to the journal before the first change.

use std::collections::hash_map::Entry as Entry_;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::windows::io::{AsHandle, OwnedHandle};
use std::path::PathBuf;

use conn_power::job::Job;
use conn_power::restore::{Entry, RestoreList};
use conn_power::{apps, nvapi, process};

use crate::journal::{Journal, Original};
use crate::limits::{GPU_CLASSES, GPU_NORMAL, Limits, NORMAL};
use crate::sample::App;

/// The key for the limits that reach every other app.
pub const OTHERS: &str = "*others";

struct Held {
    handle: OwnedHandle,
    applied: Limits,
    original: Original,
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
    frame_caps: HashMap<String, u32>,
    /// Single processes suspended or re-prioritised from their details.
    manual: Manual,
}

type Manual = HashMap<u32, (OwnedHandle, Original)>;

impl Engine {
    pub fn new(journal: PathBuf) -> Self {
        Self {
            journal,
            restore: RestoreList::default_location(),
            jobs: HashMap::new(),
            held: HashMap::new(),
            members: HashSet::new(),
            frame_caps: HashMap::new(),
            manual: HashMap::new(),
        }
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
        for app in running.iter().filter(|a| !a.kind.locked()) {
            let limits = match wanted.get(&app.key) {
                Some(own) => Some(own),
                None if chosen.contains(&app.key) => None,
                None => others,
            };
            if let Some(limits) = limits.filter(|l| !l.is_neutral()) {
                apps_wanted.insert(app.key.as_str(), (app, limits.clone()));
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
        for pid in leaving {
            if let Some(held) = self.held.remove(&pid) {
                put_back(held.handle.as_handle(), &held.original, &mut failed);
            }
        }

        // A job whose app wants nothing any more is lifted.
        for (key, app_job) in &mut self.jobs {
            let now = apps_wanted
                .get(key.as_str())
                .map(|(_, l)| l.clone())
                .unwrap_or_default();
            if app_job.applied != now {
                set_job(&app_job.job, &app_job.applied, &now, key, &mut failed);
                app_job.applied = now;
            }
        }

        for (pid, (app, limits)) in target {
            if let Entry_::Vacant(slot) = self.held.entry(pid) {
                let Ok(handle) = apps::open(pid) else {
                    failed.push(format!("{}: Windows refused access", app.name));
                    continue;
                };
                if apps::is_critical(handle.as_handle()) {
                    continue;
                }
                let original = Original {
                    pid,
                    started: apps::started_at(handle.as_handle()).unwrap_or(0),
                    ..Original::default()
                };
                slot.insert(Held {
                    handle,
                    applied: Limits::default(),
                    original,
                });
            }

            if limits.needs_job() && !self.jobs.contains_key(&app.key) {
                let name = format!("Local\\Conn-{}-{}", std::process::id(), app.key);
                match Job::create(Some(&name)) {
                    Ok(job) => {
                        set_job(&job, &Limits::default(), limits, &app.key, &mut failed);
                        self.jobs.insert(
                            app.key.clone(),
                            AppJob {
                                job,
                                name,
                                applied: limits.clone(),
                            },
                        );
                    }
                    Err(e) => failed.push(format!("{}: {}", app.name, e.message())),
                }
            }

            let Some(held) = self.held.get_mut(&pid) else {
                continue;
            };
            if held.applied != *limits {
                record(held.handle.as_handle(), limits, &mut held.original);
                // Saved before the change, so a crash can still be undone.
                save_journal(
                    &self.journal,
                    &self.jobs,
                    &self.held,
                    &self.manual,
                    &mut failed,
                );
                let Some(held) = self.held.get_mut(&pid) else {
                    continue;
                };
                apply(
                    held.handle.as_handle(),
                    &held.applied,
                    limits,
                    &held.original,
                    &app.name,
                    &mut failed,
                );
                held.applied = limits.clone();
            }
            if let (Some(app_job), Some(held)) = (self.jobs.get(&app.key), self.held.get(&pid))
                && self.members.insert((pid, held.original.started))
                && let Err(e) = app_job.job.assign(held.handle.as_handle())
            {
                failed.push(format!(
                    "{}: shared limit refused, {}",
                    app.name,
                    e.message()
                ));
            }
        }

        self.sync_frame_caps(running, wanted, &mut failed);
        save_journal(
            &self.journal,
            &self.jobs,
            &self.held,
            &self.manual,
            &mut failed,
        );
        failed.sort();
        failed.dedup();
        failed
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
            let profile = profile_name(&key);
            match nvapi::remove_profile(&profile) {
                Ok(()) => {
                    self.frame_caps.remove(&key);
                    let _ = self.restore.remove(&Entry::FrameCapProfile(profile));
                }
                Err(e) => failed.push(format!("{key}: frame cap not removed, {e}")),
            }
        }
        for (key, fps) in now {
            if self.frame_caps.get(key) == Some(&fps) {
                continue;
            }
            let Some(app) = running.iter().find(|a| a.key == key) else {
                continue;
            };
            let profile = profile_name(key);
            if let Err(e) = self.restore.add(Entry::FrameCapProfile(profile.clone())) {
                failed.push(format!("{}: cannot save the restore list, {e}", app.name));
                continue;
            }
            // Remembered even when it fails, so it is not retried every second.
            self.frame_caps.insert(key.to_owned(), fps);
            if let Err(e) = nvapi::set_frame_cap(&profile, key, fps) {
                failed.push(format!("{}: frame cap refused, {e}", app.name));
            }
        }
    }

    /// ALL OFF: every changed value goes back.
    pub fn release_all(&mut self) -> Vec<String> {
        let mut failed = Vec::new();
        for app_job in self.jobs.values_mut() {
            failed.extend(app_job.job.release_all());
            app_job.applied = Limits::default();
        }
        for (_, held) in self.held.drain() {
            put_back(held.handle.as_handle(), &held.original, &mut failed);
        }
        self.frame_caps.clear();
        for (_, (handle, original)) in self.manual.drain() {
            put_back(handle.as_handle(), &original, &mut failed);
        }
        failed.extend(self.restore.restore_all());
        save_journal(
            &self.journal,
            &self.jobs,
            &self.held,
            &self.manual,
            &mut failed,
        );
        failed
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
            if apps::is_critical(handle.as_handle()) {
                return Err("Windows needs this program to run".to_owned());
            }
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
        save_journal(
            &self.journal,
            &self.jobs,
            &self.held,
            &self.manual,
            &mut failed,
        );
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

    /// Forget what was applied, after someone else put it back.
    pub fn forget(&mut self) {
        let _ = self.release_all();
    }
}

fn profile_name(key: &str) -> String {
    format!("Conn frame cap {key}")
}

fn save_journal(
    path: &std::path::Path,
    jobs: &HashMap<String, AppJob>,
    held: &HashMap<u32, Held>,
    manual: &Manual,
    failed: &mut Vec<String>,
) {
    let journal = Journal {
        jobs: jobs
            .values()
            .filter(|j| j.applied.needs_job())
            .map(|j| j.name.clone())
            .collect(),
        programs: held
            .values()
            .map(|h| h.original.clone())
            .chain(manual.values().map(|(_, o)| o.clone()))
            .collect(),
    };
    if let Err(e) = journal.save(path) {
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
    o.ram_loaded |= want.ram_loaded.is_some();
    o.paused |= want.paused;
}

fn apply(
    process: std::os::windows::io::BorrowedHandle<'_>,
    old: &Limits,
    new: &Limits,
    original: &Original,
    name: &str,
    failed: &mut Vec<String>,
) {
    let mut check = |what: &str, r: windows::core::Result<()>| {
        if let Err(e) = r {
            failed.push(format!("{name}: {what} refused, {}", e.message()));
        }
    };
    if old.priority != new.priority {
        let level = if new.priority == NORMAL {
            original.class.unwrap_or(NORMAL)
        } else {
            new.priority
        };
        check("priority", apps::set_class(process, level));
    }
    if old.cores != new.cores {
        let mask = if new.cores == 0 {
            original.affinity
        } else {
            Some(new.cores)
        };
        if let Some(mask) = mask {
            check("cores", apps::set_affinity(process, mask as usize));
        }
    }
    if old.gpu != new.gpu {
        let class = if new.gpu == GPU_NORMAL {
            original.gpu.unwrap_or(GPU_CLASSES[GPU_NORMAL])
        } else {
            GPU_CLASSES[new.gpu]
        };
        check("GPU priority", apps::set_gpu_class(process, class));
    }
    if old.efficiency != new.efficiency {
        let on = new.efficiency || original.efficiency.unwrap_or(false);
        check("efficiency mode", apps::set_efficiency(process, on));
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
    if old.ram_loaded != new.ram_loaded {
        let _ = process::enable_working_set_privilege();
        match new.ram_loaded {
            Some(max) => check("RAM cap", process::cap_loaded_memory(process, max as usize)),
            None => check("RAM cap", process::release_loaded_memory(process)),
        }
    }
    if old.paused != new.paused {
        check("pause", process::set_paused(process, new.paused));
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
            job.memory_cap(new.ram_total.map(|b| b as usize)),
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
}

/// Undo a journal left on disk. Used by the hang guard and after a crash.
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
    if apps::is_critical(handle.as_handle()) {
        return Err("Windows needs this program to run".to_owned());
    }
    process::end(handle.as_handle()).map_err(|e| e.message())
}

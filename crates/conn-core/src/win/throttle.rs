//! Holding an app to a share of the graphics card by pausing it in short
//! bursts. Windows has no such limit to set, and a paused program sends the
//! card no new work.
//!
//! Every pause ends by itself: when the limit goes, when this is dropped, and
//! when no word comes for a while. The hang guard resumes the programs if Conn
//! is gone.

use std::collections::HashMap;
use std::os::windows::io::{AsHandle, OwnedHandle};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use conn_power::process;

use crate::plan::Pace;
use crate::win::gpu::Nodes;

/// How long a limited app runs between two pauses.
pub const RUN: Duration = Duration::from_millis(15);
/// How often the card is read for each limited app.
const LOOK: Duration = Duration::from_millis(100);
/// With no word for this long, every app is let run.
const DEAD_MAN: Duration = Duration::from_secs(30);

/// One app's processes, which pause and run together.
struct Group {
    members: Vec<(u32, OwnedHandle)>,
    off: Duration,
    paused: bool,
    until: Instant,
    cap: u32,
    pace: Pace,
    /// When the card was last read, and each member's running times then.
    seen: Option<(Instant, HashMap<u32, Vec<i64>>)>,
    /// Whether the last read worked, so that `off` comes from `pace`.
    fast: bool,
}

impl Group {
    /// Read what the app used since the last look and set the pause from it.
    fn look(&mut self, nodes: &Nodes, now: Instant) {
        if self.seen.as_ref().is_some_and(|(at, _)| now - *at < LOOK) {
            return;
        }
        let times: HashMap<u32, Vec<i64>> = self
            .members
            .iter()
            .filter_map(|(pid, handle)| Some((*pid, nodes.times(handle.as_handle())?)))
            .collect();
        self.fast = !times.is_empty();
        if let Some((at, before)) = &self.seen
            && self.fast
        {
            let seconds = (now - *at).as_secs_f32();
            // As the shown value: each process's busiest engine, added up.
            let used: f32 = times
                .iter()
                .filter_map(|(pid, after)| {
                    let most = after
                        .iter()
                        .zip(before.get(pid)?)
                        .map(|(a, b)| a - b)
                        .max()?;
                    Some((most as f32 / 1e5 / seconds).clamp(0.0, 100.0))
                })
                .sum();
            let run = RUN.as_secs_f32() * 1000.0;
            let pause = self.pace.next(used, seconds, self.cap as f32, run);
            self.off = Duration::from_secs_f32(pause / 1000.0);
        }
        self.seen = Some((now, times));
    }

    fn set(&mut self, paused: bool) {
        if self.paused != paused {
            for (_, handle) in &self.members {
                // One that has ended needs nothing.
                let _ = process::set_paused(handle.as_handle(), paused);
            }
            self.paused = paused;
        }
    }
}

struct State {
    groups: HashMap<String, Group>,
    fed: Instant,
    stop: bool,
}

impl State {
    fn release(&mut self) {
        for group in self.groups.values_mut() {
            group.set(false);
        }
        self.groups.clear();
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What one app is to get: its processes, its limit, and the pause to use when
/// the card cannot be read quickly.
pub struct Want {
    pub members: Vec<(u32, OwnedHandle)>,
    pub off: Duration,
    pub cap: u32,
}

#[derive(Default)]
pub struct Throttle {
    running: Option<(Arc<Mutex<State>>, JoinHandle<()>)>,
}

impl Throttle {
    /// Replace what is held. An app left out runs freely again.
    pub fn set(&mut self, wanted: HashMap<String, Want>) {
        if wanted.is_empty() && self.running.is_none() {
            return;
        }
        let (state, _) = self.running.get_or_insert_with(start);
        let mut state = lock(state);
        state.fed = Instant::now();
        state.groups.retain(|key, group| {
            let kept = wanted.contains_key(key);
            if !kept {
                group.set(false);
            }
            kept
        });
        for (key, want) in wanted {
            let group = state.groups.entry(key).or_insert_with(|| Group {
                members: Vec::new(),
                off: want.off,
                paused: false,
                until: Instant::now(),
                cap: want.cap,
                pace: Pace::new(want.cap as f32),
                seen: None,
                fast: false,
            });
            if group.cap != want.cap {
                group.cap = want.cap;
                group.pace = Pace::new(want.cap as f32);
                group.fast = false;
            }
            if !group.fast {
                group.off = want.off;
            }
            let same = group.members.len() == want.members.len()
                && group
                    .members
                    .iter()
                    .zip(&want.members)
                    .all(|(a, b)| a.0 == b.0);
            if !same {
                // Whoever leaves must not stay paused.
                group.set(false);
                group.members = want.members;
            }
        }
    }

    /// The pause an app has now, when the fast read sets it.
    pub fn pause(&self, key: &str) -> Option<Duration> {
        let (state, _) = self.running.as_ref()?;
        lock(state)
            .groups
            .get(key)
            .filter(|g| g.fast)
            .map(|g| g.off)
    }

    /// Let these processes run, before their other values are put back.
    pub fn free(&mut self, pids: &[u32]) {
        let Some((state, _)) = &self.running else {
            return;
        };
        for group in lock(state).groups.values_mut() {
            if group.members.iter().any(|(pid, _)| pids.contains(pid)) {
                group.set(false);
                group.members.retain(|(pid, _)| !pids.contains(pid));
            }
        }
    }

    /// Let everything run.
    pub fn clear(&mut self) {
        if let Some((state, _)) = &self.running {
            lock(state).release();
        }
    }
}

impl Drop for Throttle {
    fn drop(&mut self) {
        if let Some((state, thread)) = self.running.take() {
            lock(&state).stop = true;
            let _ = thread.join();
        }
    }
}

fn start() -> (Arc<Mutex<State>>, JoinHandle<()>) {
    let state = Arc::new(Mutex::new(State {
        groups: HashMap::new(),
        fed: Instant::now(),
        stop: false,
    }));
    let shared = state.clone();
    let thread = thread::spawn(move || {
        // Ahead of the programs it pauses, or a busy PC stretches a pause.
        let _ = process::raise_this_thread();
        let nodes = Nodes::find();
        loop {
            let idle = {
                let mut state = lock(&shared);
                if state.stop {
                    state.release();
                    return;
                }
                let stale = state.fed.elapsed() > DEAD_MAN;
                let now = Instant::now();
                for group in state.groups.values_mut() {
                    if !stale {
                        group.look(&nodes, now);
                    }
                    if stale || group.off.is_zero() {
                        group.set(false);
                    } else if now >= group.until {
                        let pause = !group.paused;
                        group.set(pause);
                        group.until = now + if pause { group.off } else { RUN };
                    }
                }
                stale || state.groups.values().all(|g| g.off.is_zero())
            };
            thread::sleep(Duration::from_millis(if idle { 50 } else { 3 }));
        }
    });
    (state, thread)
}

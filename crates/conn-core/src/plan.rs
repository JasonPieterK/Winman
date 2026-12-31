//! The sums behind the limits: how a cap on a whole app is shared between its
//! processes, what stands in when Windows refuses a percentage, and which
//! helper programs belong to which app.

use std::collections::HashMap;

/// The cores that stand in for a CPU percentage, one bit each. The last cores
/// are used, so the first ones stay free for everything else.
pub fn cores_for(percent: u32, cores: usize) -> u64 {
    let cores = cores.clamp(1, 64);
    let wanted = (percent.min(100) as usize * cores + 50) / 100;
    let wanted = wanted.clamp(1, cores);
    let all = if cores == 64 {
        u64::MAX
    } else {
        (1u64 << cores) - 1
    };
    let skip = cores - wanted;
    (all >> skip) << skip
}

/// The smallest share of a RAM cap one process is held to.
const LEAST: u64 = 8 * 1024 * 1024;

/// Split a cap on a whole app between its processes, by what each uses now.
pub fn shares(cap: u64, used: &[u64]) -> Vec<u64> {
    let total: u64 = used.iter().sum();
    let count = used.len().max(1) as u64;
    used.iter()
        .map(|&u| {
            let share = if total == 0 {
                cap / count
            } else {
                (u128::from(cap) * u128::from(u) / u128::from(total)) as u64
            };
            share.max(LEAST)
        })
        .collect()
}

/// What the grouping needs to know about one process.
#[derive(Debug, Clone)]
pub struct Member<'a> {
    pub pid: u32,
    pub parent: u32,
    pub started: u64,
    /// The file name, lower case.
    pub name: &'a str,
    /// The folder it runs from, lower case, empty when unknown.
    pub folder: &'a str,
    /// Whether it is an ordinary program.
    pub ordinary: bool,
}

/// Programs that are only ever a part of the one that started them.
const PARTS: &[&str] = &["msedgewebview2.exe"];
/// Words in the name of a helper that lives under its app's folder.
const HELPERS: &[&str] = &["helper", "crashpad", "cefprocess", "cefsubprocess"];

fn belongs(child: &Member, parent: &Member) -> bool {
    if !child.ordinary || !parent.ordinary || parent.started > child.started {
        return false;
    }
    if PARTS.contains(&child.name) {
        return true;
    }
    if parent.folder.is_empty() || parent.folder.contains(r"\windows") {
        return false;
    }
    child.folder == parent.folder
        || (HELPERS.iter().any(|h| child.name.contains(h))
            && child.folder.starts_with(parent.folder))
}

/// For each process that is a part of another, the process whose app it is in.
pub fn owners(list: &[Member]) -> HashMap<u32, u32> {
    let by_pid: HashMap<u32, &Member> = list.iter().map(|m| (m.pid, m)).collect();
    let mut owners = HashMap::new();
    for member in list {
        let mut at = member;
        // A short walk; the limit guards against reused process ids.
        for _ in 0..16 {
            match by_pid.get(&at.parent) {
                Some(parent) if parent.pid != at.pid && belongs(at, parent) => at = parent,
                _ => break,
            }
        }
        if at.pid != member.pid && at.name != member.name {
            owners.insert(member.pid, at.pid);
        }
    }
    owners
}

/// The longest pause a graphics limit uses, in milliseconds.
pub const MOST_PAUSE: f32 = 600.0;

/// How long to pause an app between `run` milliseconds of running, given what
/// it `used` of the card with the pause it had and what it may use.
pub fn next_pause(pause: f32, used: f32, cap: f32, run: f32) -> f32 {
    let ratio = (used.max(1.0) / cap.max(1.0)).clamp(0.5, 2.0);
    let period = (run + pause) * ratio.powf(0.7);
    (period - run).clamp(0.0, MOST_PAUSE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cores_stand_in_for_a_percentage() {
        assert_eq!(cores_for(100, 12), 0xFFF);
        // 20% of 12 is 2.4: two cores, the last two.
        assert_eq!(cores_for(20, 12), 0xC00);
        assert_eq!(cores_for(1, 12), 0x800);
        assert_eq!(cores_for(50, 64), 0xFFFF_FFFF_0000_0000);
    }

    #[test]
    fn a_pause_grows_while_over_and_goes_when_under() {
        let mut pause = 0.0;
        // An app that fills the card while it runs, held to 30 percent.
        let used = |pause: f32| 100.0 * 15.0 / (15.0 + pause);
        for _ in 0..30 {
            pause = next_pause(pause, used(pause), 30.0, 15.0);
        }
        assert!((used(pause) - 30.0).abs() < 1.0, "{}", used(pause));
        for _ in 0..30 {
            pause = next_pause(pause, 5.0, 30.0, 15.0);
        }
        assert_eq!(pause, 0.0);
        assert_eq!(next_pause(MOST_PAUSE, 100.0, 10.0, 15.0), MOST_PAUSE);
    }

    #[test]
    fn a_cap_is_shared_by_use() {
        const MB: u64 = 1024 * 1024;
        assert_eq!(
            shares(400 * MB, &[300 * MB, 100 * MB]),
            [300 * MB, 100 * MB]
        );
        assert_eq!(shares(400 * MB, &[0, 0]), [200 * MB, 200 * MB]);
        assert_eq!(shares(400 * MB, &[1000 * MB, 0]), [400 * MB, 8 * MB]);
    }

    #[test]
    fn helpers_join_the_app_that_started_them() {
        let member = |pid, parent, name, folder| Member {
            pid,
            parent,
            started: u64::from(pid),
            name,
            folder,
            ordinary: true,
        };
        let list = [
            member(1, 0, "player.exe", r"c:\app"),
            member(2, 1, "agent.exe", r"c:\app"),
            member(3, 2, "msedgewebview2.exe", r"c:\edge"),
            member(4, 1, "steamwebhelper.exe", r"c:\app\bin\cef"),
            member(5, 1, "game.exe", r"c:\app\steamapps\game"),
            member(6, 1, "player.exe", r"c:\app"),
        ];
        let owners = owners(&list);
        assert_eq!(owners.get(&2), Some(&1));
        assert_eq!(owners.get(&3), Some(&1));
        assert_eq!(owners.get(&4), Some(&1));
        // A game it launched keeps its own limits; so does its own name.
        assert_eq!(owners.get(&5), None);
        assert_eq!(owners.get(&6), None);
    }
}

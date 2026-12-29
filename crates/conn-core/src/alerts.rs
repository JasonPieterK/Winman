//! Warns when the processor or memory stays nearly full.

/// Percent that counts as nearly full.
pub const HIGH: f32 = 90.0;
/// Seconds it must stay there.
const HOLD: u64 = 30;
/// Seconds before the same warning is given again.
const AGAIN: u64 = 10 * 60;

#[derive(Default)]
struct One {
    since: Option<u64>,
    told: Option<u64>,
}

impl One {
    fn add(&mut self, percent: f32, now: u64) -> bool {
        if percent < HIGH {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let due = now.saturating_sub(since) >= HOLD
            && self.told.is_none_or(|at| now.saturating_sub(at) >= AGAIN);
        if due {
            self.told = Some(now);
        }
        due
    }
}

#[derive(Default)]
pub struct Watcher {
    cpu: One,
    memory: One,
}

impl Watcher {
    /// Take one reading, in percent, and say what to warn about.
    pub fn add(&mut self, cpu: f32, memory: f32, now: u64) -> Option<&'static str> {
        let cpu = self.cpu.add(cpu, now);
        let memory = self.memory.add(memory, now);
        match (cpu, memory) {
            (true, true) => Some("The processor and memory have been nearly full for 30 seconds."),
            (true, false) => Some("The processor has been nearly full for 30 seconds."),
            (false, true) => Some("Memory has been nearly full for 30 seconds."),
            (false, false) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_after_it_holds_and_not_again_too_soon() {
        let mut w = Watcher::default();
        assert!(w.add(95.0, 10.0, 100).is_none());
        assert!(w.add(95.0, 10.0, 129).is_none());
        assert!(w.add(95.0, 10.0, 130).unwrap().contains("processor"));
        assert!(w.add(95.0, 10.0, 200).is_none());
        // A dip starts the count again.
        assert!(w.add(20.0, 10.0, 900).is_none());
        assert!(w.add(95.0, 10.0, 901).is_none());
        assert!(w.add(95.0, 10.0, 931).is_some());
    }
}

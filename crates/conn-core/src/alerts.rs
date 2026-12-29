//! Warns when the processor or memory stays nearly full.

/// Percent that counts as nearly full, unless chosen otherwise.
pub const HIGH: f32 = 90.0;
/// Seconds it must stay there, unless chosen otherwise.
pub const HOLD: u64 = 30;
/// Seconds before the same warning is given again.
const AGAIN: u64 = 10 * 60;

#[derive(Default)]
struct One {
    since: Option<u64>,
    told: Option<u64>,
}

impl One {
    fn add(&mut self, percent: f32, high: f32, hold: u64, now: u64) -> bool {
        if percent < high {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let due = now.saturating_sub(since) >= hold
            && self.told.is_none_or(|at| now.saturating_sub(at) >= AGAIN);
        if due {
            self.told = Some(now);
        }
        due
    }
}

pub struct Watcher {
    cpu: One,
    memory: One,
    pub high_cpu: f32,
    pub high_memory: f32,
    pub hold: u64,
}

impl Default for Watcher {
    fn default() -> Self {
        Self {
            cpu: One::default(),
            memory: One::default(),
            high_cpu: HIGH,
            high_memory: HIGH,
            hold: HOLD,
        }
    }
}

impl Watcher {
    /// Take one reading, in percent, and say what to warn about.
    pub fn add(&mut self, cpu: f32, memory: f32, now: u64) -> Option<String> {
        let cpu = self.cpu.add(cpu, self.high_cpu, self.hold, now);
        let memory = self.memory.add(memory, self.high_memory, self.hold, now);
        let what = match (cpu, memory) {
            (true, true) => "The processor and memory have",
            (true, false) => "The processor has",
            (false, true) => "Memory has",
            (false, false) => return None,
        };
        Some(format!(
            "{what} been nearly full for {} seconds.",
            self.hold
        ))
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

//! When is the PC hung? Pure rules, so they can be tested anywhere.

use std::time::Duration;

/// Conn counts as stopped after this long without a heartbeat.
pub const HEARTBEAT_LIMIT: Duration = Duration::from_secs(3);

/// Judges a normal-priority canary that should tick ten times a second.
#[derive(Debug, Default)]
pub struct CanaryWatch {
    armed: bool,
    bad_seconds: u32,
}

/// Ticks in one second that mean the PC is responsive.
pub const HEALTHY_TICKS: u32 = 5;
/// Ticks in one second below this count as starved.
pub const STARVED_TICKS: u32 = 3;
const BAD_SECONDS_FOR_HANG: u32 = 2;

impl CanaryWatch {
    /// Feed the tick count of the last second. True means hung.
    ///
    /// Nothing is reported until one healthy second was seen, so a slow start
    /// is not taken for a hang.
    pub fn second(&mut self, ticks: u32) -> bool {
        if ticks >= HEALTHY_TICKS {
            self.armed = true;
        }
        if self.armed && ticks < STARVED_TICKS {
            self.bad_seconds += 1;
        } else {
            self.bad_seconds = 0;
        }
        self.bad_seconds >= BAD_SECONDS_FOR_HANG
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_start_is_not_a_hang() {
        let mut w = CanaryWatch::default();
        assert!(!w.second(0));
        assert!(!w.second(0));
        assert!(!w.second(0));
    }

    #[test]
    fn two_starved_seconds_are_a_hang() {
        let mut w = CanaryWatch::default();
        assert!(!w.second(10));
        assert!(!w.second(1));
        assert!(w.second(0));
    }

    #[test]
    fn one_slow_second_is_forgiven() {
        let mut w = CanaryWatch::default();
        assert!(!w.second(10));
        assert!(!w.second(0));
        assert!(!w.second(9));
        assert!(!w.second(0));
    }
}

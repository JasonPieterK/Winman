//! When does a measured number count as "it worked"?

use crate::report::Outcome;

/// CPU use as a share of the whole PC: before, under a 25% cap, after.
pub fn cpu_cap(before: f64, capped: f64, after: f64) -> Outcome {
    let limited = before >= 0.5 && capped <= 0.32;
    let restored = after >= before * 0.8;
    pass_if(limited && restored)
}

/// Bytes per second: before, under `cap`, after.
pub fn upload_cap(before: f64, cap: f64, capped: f64, after: f64) -> Outcome {
    let limited = before >= cap * 2.0 && capped <= cap * 1.35;
    let restored = after >= cap * 2.0;
    pass_if(limited && restored)
}

/// Frames per second: before, under a 30 cap, after.
pub fn frame_cap(before: f64, capped: f64, after: f64) -> Outcome {
    let limited = (24.0..=34.0).contains(&capped);
    let restored = before > 45.0 && after > 45.0;
    pass_if(limited && restored)
}

/// The first program's part of all the frames drawn.
pub fn share(first: f64, second: f64) -> f64 {
    first / (first + second).max(0.1)
}

/// A move in share below this is noise.
pub const USEFUL_SHARE: f64 = 0.10;

/// Two programs, ranked one way and then the other: how far the first one's
/// share moved. Which of them Windows favored to begin with cancels out.
pub fn swing(first_ranked: (f64, f64), second_ranked: (f64, f64)) -> f64 {
    share(first_ranked.0, first_ranked.1) - share(second_ranked.0, second_ranked.1)
}

/// A swing below this is noise.
pub const USEFUL_SWING: f64 = 0.15;

/// A method that hands the GPU to one program: its frames alone, while another
/// competes, and with the method on. Without real competition there is nothing
/// to win back, so nothing is shown either way.
pub fn hand_over(alone: f64, competing: f64, helped: f64) -> Outcome {
    if competing > alone * 0.8 {
        Outcome::Unclear
    } else if helped >= competing * 1.2 {
        Outcome::Pass
    } else {
        Outcome::Dropped
    }
}

/// What one test program had after the RAM was filled: MB still loaded, and
/// how long it took to read all of its 256 MB again.
#[derive(Debug, Clone, Copy)]
pub struct Left {
    pub megabytes: usize,
    pub millis: u128,
}

/// Reading loaded memory takes a few milliseconds; this long means Windows had
/// put it away on disk.
const SLOW_MILLIS: u128 = 200;

/// Did the pressure push this program below the 128 MB floor, or to disk?
/// A lighter trim proves nothing: the pages are still in RAM.
fn hurt(left: Left) -> bool {
    left.megabytes < 115 || left.millis >= SLOW_MILLIS
}

/// Is `worse` clearly worse off than `better`?
fn worse_off(worse: Left, better: Left) -> bool {
    worse.megabytes + 32 <= better.megabytes
        || (worse.millis >= SLOW_MILLIS && worse.millis >= better.millis * 2)
}

/// A program with a 128 MB minimum against an ordinary one.
pub fn kept_loaded(protected: Left, plain: Left) -> Outcome {
    if !hurt(plain) {
        Outcome::Unclear
    } else if worse_off(plain, protected) && protected.megabytes >= 115 {
        Outcome::Pass
    } else {
        Outcome::Dropped
    }
}

/// Did the low-priority program give up memory first?
pub fn gave_up_first(low: Left, plain: Left) -> Outcome {
    if !hurt(low) && !hurt(plain) {
        Outcome::Unclear
    } else if worse_off(low, plain) {
        Outcome::Pass
    } else {
        Outcome::Dropped
    }
}

fn pass_if(ok: bool) -> Outcome {
    if ok { Outcome::Pass } else { Outcome::Fail }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu() {
        assert_eq!(cpu_cap(0.95, 0.25, 0.94), Outcome::Pass);
        assert_eq!(cpu_cap(0.95, 0.90, 0.94), Outcome::Fail);
        assert_eq!(cpu_cap(0.95, 0.25, 0.25), Outcome::Fail);
    }

    #[test]
    fn upload() {
        assert_eq!(upload_cap(4e6, 1e6, 1.05e6, 3.8e6), Outcome::Pass);
        assert_eq!(upload_cap(4e6, 1e6, 3.9e6, 3.8e6), Outcome::Fail);
        assert_eq!(upload_cap(4e6, 1e6, 1e6, 1e6), Outcome::Fail);
    }

    #[test]
    fn frames() {
        assert_eq!(frame_cap(400.0, 30.0, 390.0), Outcome::Pass);
        assert_eq!(frame_cap(400.0, 380.0, 390.0), Outcome::Fail);
        assert_eq!(frame_cap(400.0, 30.0, 30.0), Outcome::Fail);
    }

    #[test]
    fn gpu() {
        assert!((share(30.0, 10.0) - 0.75).abs() < 1e-9);
        // The numbers from the second run on the user's card.
        assert!(swing((63.0, 16.0), (36.0, 45.0)) > USEFUL_SWING);
        assert!(swing((34.0, 34.0), (34.0, 34.0)) < USEFUL_SWING);
        assert_eq!(hand_over(80.0, 40.0, 75.0), Outcome::Pass);
        assert_eq!(hand_over(80.0, 72.0, 81.0), Outcome::Unclear);
        assert_eq!(hand_over(80.0, 40.0, 42.0), Outcome::Dropped);
    }

    #[test]
    fn memory_under_pressure() {
        let left = |megabytes, millis| Left { megabytes, millis };
        assert_eq!(kept_loaded(left(128, 40), left(20, 900)), Outcome::Pass);
        assert_eq!(kept_loaded(left(10, 900), left(20, 900)), Outcome::Dropped);
        assert_eq!(kept_loaded(left(256, 5), left(250, 6)), Outcome::Unclear);
        assert_eq!(kept_loaded(left(131, 30), left(131, 30)), Outcome::Unclear);
        assert_eq!(gave_up_first(left(10, 900), left(200, 20)), Outcome::Pass);
        assert_eq!(gave_up_first(left(131, 900), left(131, 100)), Outcome::Pass);
        assert_eq!(
            gave_up_first(left(100, 50), left(110, 50)),
            Outcome::Dropped
        );
        assert_eq!(
            gave_up_first(left(131, 50), left(131, 53)),
            Outcome::Unclear
        );
        assert_eq!(gave_up_first(left(256, 5), left(256, 5)), Outcome::Unclear);
    }
}

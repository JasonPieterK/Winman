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

/// GPU priority between two programs, neither in front: each must gain when it
/// is the one ranked higher, or it is not the ranking that moved the numbers.
pub fn both_ways(first_gain: f64, second_gain: f64) -> Outcome {
    match (first_gain >= USEFUL_SHARE, second_gain >= USEFUL_SHARE) {
        (true, true) => Outcome::Pass,
        (false, false) => Outcome::Dropped,
        _ => Outcome::Unclear,
    }
}

/// A method that hands the GPU to the chosen program must speed it up by this.
pub const USEFUL_SPEEDUP: f64 = 1.2;

/// Loaded memory under pressure, in MB: a program with a minimum, and one
/// without. `held` is what each started with.
pub fn kept_loaded(held: usize, protected: usize, plain: usize) -> Outcome {
    if plain > held / 2 {
        Outcome::Unclear
    } else if protected >= 115 {
        Outcome::Pass
    } else {
        Outcome::Dropped
    }
}

/// Did the low-priority program give up memory first?
pub fn gave_up_first(held: usize, low: usize, plain: usize) -> Outcome {
    if low > held * 3 / 4 && plain > held * 3 / 4 {
        Outcome::Unclear
    } else if low * 10 <= plain * 6 {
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
        assert_eq!(both_ways(0.3, 0.3), Outcome::Pass);
        assert_eq!(both_ways(0.01, 0.4), Outcome::Unclear);
        assert_eq!(both_ways(0.01, -0.1), Outcome::Dropped);
    }

    #[test]
    fn memory_under_pressure() {
        assert_eq!(kept_loaded(256, 128, 20), Outcome::Pass);
        assert_eq!(kept_loaded(256, 10, 20), Outcome::Dropped);
        assert_eq!(kept_loaded(256, 256, 250), Outcome::Unclear);
        assert_eq!(gave_up_first(256, 10, 200), Outcome::Pass);
        assert_eq!(gave_up_first(256, 100, 110), Outcome::Dropped);
        assert_eq!(gave_up_first(256, 256, 256), Outcome::Unclear);
    }
}

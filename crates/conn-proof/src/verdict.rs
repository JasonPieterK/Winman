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

/// How much the first program gained over the second.
pub fn gpu_gain(first: (f64, f64), second: (f64, f64)) -> f64 {
    let (a0, b0) = first;
    let (a1, b1) = second;
    let before = a0 / b0.max(0.1);
    let after = a1 / b1.max(0.1);
    after / before.max(0.001)
}

/// A gain below this is noise.
pub const USEFUL_GPU_GAIN: f64 = 1.2;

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
        assert!(gpu_gain((20.0, 20.0), (30.0, 10.0)) > USEFUL_GPU_GAIN);
        assert!(gpu_gain((20.0, 20.0), (21.0, 20.0)) < USEFUL_GPU_GAIN);
    }
}

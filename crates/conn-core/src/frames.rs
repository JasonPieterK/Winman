//! From the moments frames were shown to frames a second.

use std::collections::HashMap;

/// Who said a frame was shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// The program's own graphics library.
    Program,
    /// Windows' graphics kernel, which also sees the programs the first
    /// does not.
    Kernel,
}

/// The longest wait between two frames that still counts as playing.
const STALL: i64 = 10_000_000;
/// Fewer gaps than this say nothing.
const LEAST: usize = 30;
/// More than enough for one side of a check; stops a runaway.
const MOST: usize = 200_000;

/// Moments in 100 ns, for each process and each surface it draws on.
#[derive(Debug, Default, Clone)]
pub struct Frames {
    by: HashMap<(u32, Source, u64), Vec<i64>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fps {
    pub average: f32,
    /// What 99 frames in 100 are faster than: the "1% low".
    pub low: f32,
}

impl Frames {
    pub fn add(&mut self, pid: u32, source: Source, surface: u64, at: i64) {
        let list = self.by.entry((pid, source, surface)).or_default();
        if list.len() < MOST {
            list.push(at);
        }
    }

    pub fn append(&mut self, more: Frames) {
        for (key, mut moments) in more.by {
            let list = self.by.entry(key).or_default();
            if list.len() + moments.len() <= MOST {
                list.append(&mut moments);
            }
        }
    }

    /// The figures for the surface these processes drew on most. The kernel's
    /// count is only used when a program's own library said nothing.
    pub fn of(&self, pids: &[u32]) -> Option<Fps> {
        [Source::Program, Source::Kernel]
            .into_iter()
            .find_map(|source| {
                self.by
                    .iter()
                    .filter(|((pid, from, _), _)| *from == source && pids.contains(pid))
                    .max_by_key(|(_, moments)| moments.len())
                    .and_then(|(_, moments)| stats(moments))
            })
    }
}

fn stats(moments: &[i64]) -> Option<Fps> {
    let mut sorted = moments.to_vec();
    sorted.sort_unstable();
    let mut gaps: Vec<i64> = sorted
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|gap| (1..STALL).contains(gap))
        .collect();
    if gaps.len() < LEAST {
        return None;
    }
    gaps.sort_unstable();
    let total: i64 = gaps.iter().sum();
    let slow = gaps[(gaps.len() * 99 / 100).min(gaps.len() - 1)];
    Some(Fps {
        average: (gaps.len() as f64 * 1e7 / total as f64) as f32,
        low: (1e7 / slow as f64) as f32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_steady_game_reads_its_rate() {
        let mut frames = Frames::default();
        // 100 frames a second, and one stall that does not count.
        for i in 0..300 {
            frames.add(7, Source::Program, 1, i * 100_000);
        }
        frames.add(7, Source::Program, 1, 300 * 100_000 + 40_000_000);
        // A second, quieter surface and the kernel's copy are left out.
        for i in 0..50 {
            frames.add(7, Source::Program, 2, i * 500_000);
            frames.add(7, Source::Kernel, 0, i * 10_000);
        }
        let fps = frames.of(&[7]).unwrap();
        assert!((fps.average - 100.0).abs() < 0.1);
        assert!((fps.low - 100.0).abs() < 0.1);
        assert_eq!(frames.of(&[8]), None);
    }

    #[test]
    fn slow_frames_pull_the_low_figure_down() {
        let mut frames = Frames::default();
        let mut at = 0;
        for i in 0..500 {
            at += if i % 50 == 0 { 500_000 } else { 100_000 };
            frames.add(7, Source::Kernel, 0, at);
        }
        let fps = frames.of(&[7]).unwrap();
        assert!(fps.average > 90.0);
        assert!((fps.low - 20.0).abs() < 0.1);
    }
}

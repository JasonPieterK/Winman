//! The last minute of totals, read several times a second, so the graphs move
//! all the time instead of jumping once a second.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use conn_core::pulse::Pulse;

use super::{Conn, Metric};

/// The graphs are drawn this far behind, so the next reading is always there
/// to draw towards.
const LAG: f32 = 0.3;
/// A little more than the longest graph.
const KEEP: Duration = Duration::from_secs(65);

pub struct Frame {
    at: Instant,
    /// Per metric, in its own unit.
    total: [f64; 6],
    /// CPU, GPU and RAM of chosen apps, other apps and Windows, 0..1.
    split: [[f32; 3]; 3],
}

impl Conn {
    pub(super) fn take_pulse(&mut self, pulse: Pulse, at: Instant) {
        let now = Instant::now();
        let ram_total = self.reading.ram_total.max(1) as f64;
        let total = [
            f64::from(pulse.cpu),
            f64::from(pulse.gpu.unwrap_or(0.0)),
            pulse.ram as f64,
            pulse.vram.unwrap_or(0) as f64,
            pulse.disk as f64,
            pulse.net as f64,
        ];
        // Who uses what is only counted once a second; the parts keep that
        // shape while their sum follows the faster reading.
        let mut split = [[0.0; 3]; 3];
        if let Some(latest) = self.history.back() {
            for (m, parts) in split.iter_mut().enumerate() {
                let used = match m {
                    2 => total[m] / ram_total,
                    _ => total[m] / 100.0,
                } as f32;
                let sum: f32 = latest.split[m].iter().sum();
                for (part, share) in parts.iter_mut().zip(latest.split[m]) {
                    *part = if sum > 0.0 { share / sum * used } else { 0.0 };
                }
                if sum <= 0.0 {
                    parts[1] = used;
                }
            }
        }
        self.live.push_back(Frame { at, total, split });
        while self
            .live
            .front()
            .is_some_and(|f| now.saturating_duration_since(f.at) > KEEP)
        {
            self.live.pop_front();
        }
    }

    /// One metric over the last minute as (age in seconds, 0..1 of its top).
    pub fn trace(&self, metric: Metric) -> Vec<(f32, f32)> {
        let m = metric as usize;
        let top = match metric {
            Metric::Cpu | Metric::Gpu => 100.0,
            Metric::Ram => self.reading.ram_total as f64,
            Metric::Vram => self.reading.vram_total.unwrap_or(0) as f64,
            // Rates have no top, so the busiest moment sets it.
            Metric::Disk | Metric::Net => self.live.iter().map(|f| f.total[m]).fold(1e6, f64::max),
        };
        self.points(|f| (f.total[m] / top.max(1.0)) as f32)
    }

    /// The stacked parts of CPU, GPU or RAM: chosen, then chosen and others,
    /// then everything.
    pub fn stack(&self, metric: Metric) -> [Vec<(f32, f32)>; 3] {
        let m = (metric as usize).min(2);
        [0, 1, 2].map(|top| self.points(|f| f.split[m][..=top].iter().sum()))
    }

    fn points(&self, value: impl Fn(&Frame) -> f32) -> Vec<(f32, f32)> {
        self.live
            .iter()
            .map(|f| (f.at.elapsed().as_secs_f32() - LAG, value(f)))
            .collect()
    }

    /// How old the newest once-a-second reading counts as, for graphs made of
    /// those. It starts a second in the future and slides into view.
    pub fn glide(&self) -> f32 {
        self.tween_from.elapsed().as_secs_f32() - 1.0
    }
}

pub type Frames = VecDeque<Frame>;

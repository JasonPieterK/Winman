//! The last minute of totals, read several times a second, so the graphs move
//! all the time instead of jumping once a second.

use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use conn_core::pulse::Pulse;

use super::stack::{Layers, Parts, layers};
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
    /// Who uses what, counted once a second.
    parts: Rc<[Parts; 6]>,
}

impl Conn {
    pub(super) fn take_pulse(&mut self, pulse: Pulse, at: Instant) {
        let now = Instant::now();
        let total = [
            f64::from(pulse.cpu),
            f64::from(pulse.gpu.unwrap_or(0.0)),
            pulse.ram as f64,
            pulse.vram.unwrap_or(0) as f64,
            pulse.disk as f64,
            pulse.net as f64,
        ];
        let parts = self.history.back().map(|p| p.parts.clone());
        let parts = parts.unwrap_or_default();
        self.live.push_back(Frame { at, total, parts });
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
        let top = self.live_top(metric);
        self.points(|f| (f.total[m] / top.max(1.0)) as f32)
    }

    fn live_top(&self, metric: Metric) -> f64 {
        let m = metric as usize;
        match metric {
            Metric::Cpu | Metric::Gpu => 100.0,
            Metric::Ram => self.reading.ram_total as f64,
            Metric::Vram => self.reading.vram_total.unwrap_or(0) as f64,
            // Rates have no top, so the busiest moment sets it.
            Metric::Disk | Metric::Net => self.live.iter().map(|f| f.total[m]).fold(1e6, f64::max),
        }
    }

    /// One metric over the last minute in parts, one for each app.
    pub(super) fn stacked(&self, metric: Metric) -> Layers {
        let m = metric as usize;
        let frames: Vec<(f32, f64, &Parts)> = self
            .live
            .iter()
            .map(|f| (f.at.elapsed().as_secs_f32() - LAG, f.total[m], &f.parts[m]))
            .collect();
        layers(&self.theme, &frames, self.live_top(metric))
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

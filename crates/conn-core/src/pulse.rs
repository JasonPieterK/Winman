//! The handful of totals the live graphs need, several times a second. Far
//! cheaper than a full reading of every process.

use std::time::Instant;

use sysinfo::{MemoryRefreshKind, Networks, System};

#[derive(Debug, Clone, Copy, Default)]
pub struct Pulse {
    /// Percent of the whole PC.
    pub cpu: f32,
    pub ram: u64,
    pub gpu: Option<f32>,
    pub vram: Option<u64>,
    /// Bytes per second.
    pub disk: u64,
    pub net: u64,
}

pub struct Pulser {
    system: System,
    networks: Option<Networks>,
    last: Instant,
    #[cfg(windows)]
    cpu: crate::win::machine::Kernel,
    #[cfg(windows)]
    gpu: Option<crate::win::gpu::GpuCounters>,
    #[cfg(windows)]
    disk: Option<crate::win::machine::Total>,
}

impl Default for Pulser {
    fn default() -> Self {
        Self::new()
    }
}

impl Pulser {
    pub fn new() -> Self {
        Self {
            system: System::new().expect("this system can list its programs"),
            networks: Networks::new_with_refreshed_list().ok(),
            last: Instant::now(),
            #[cfg(windows)]
            cpu: Default::default(),
            #[cfg(windows)]
            gpu: crate::win::gpu::GpuCounters::open(),
            #[cfg(windows)]
            disk: crate::win::machine::Total::open(),
        }
    }

    pub fn read(&mut self) -> Pulse {
        let seconds = self.last.elapsed().as_secs_f64().max(0.001);
        self.last = Instant::now();
        self.system
            .refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        if let Some(networks) = &mut self.networks {
            networks.refresh(true);
        }
        let net: u64 = self
            .networks
            .iter()
            .flat_map(|n| n.values())
            .map(|n| n.received() + n.transmitted())
            .sum();
        #[allow(unused_mut)]
        let mut pulse = Pulse {
            ram: self.system.used_memory(),
            net: (net as f64 / seconds) as u64,
            ..Pulse::default()
        };
        #[cfg(windows)]
        {
            pulse.cpu = self.cpu.busy().unwrap_or(0.0);
            if let Some(sample) = self.gpu.as_mut().and_then(|g| g.sample()) {
                pulse.gpu = Some(sample.total);
                pulse.vram = sample.vram;
            }
            pulse.disk = self.disk.as_mut().map_or(0, |d| d.read());
        }
        pulse
    }
}

//! The extra readings the Performance page shows.

use sysinfo::{Disks, Networks, System};

#[derive(Debug, Clone, Default)]
pub struct Disk {
    pub name: String,
    pub mount: String,
    /// "SSD", "Hard disk" or "Disk".
    pub kind: &'static str,
    pub total: u64,
    pub free: u64,
    /// Bytes per second.
    pub read: u64,
    pub write: u64,
    /// Celsius. `None` when the disk does not say.
    pub temperature: Option<i16>,
    /// Percent of the last second it was busy.
    pub active: Option<f32>,
    /// Milliseconds a request took.
    pub response: Option<f32>,
    /// Only NVMe drives that answer.
    pub health: Option<crate::health::Health>,
}

/// Memory totals Windows keeps.
#[derive(Debug, Clone, Copy, Default)]
pub struct Memory {
    pub commit_used: u64,
    pub commit_limit: u64,
    pub commit_peak: u64,
    pub cached: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
    pub handles: u32,
    pub threads: u32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Battery {
    pub percent: u8,
    pub plugged_in: bool,
    pub seconds_left: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct Adapter {
    pub name: String,
    pub mac: String,
    pub addresses: Vec<String>,
    /// Bytes per second.
    pub down: u64,
    pub up: u64,
    /// Since Windows started.
    pub received: u64,
    pub sent: u64,
}

/// Things about the hardware that change seldom. Read when the Performance
/// page is opened.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// Name and words, such as "L3 cache" and "25 MB".
    pub cpu: Vec<(&'static str, String)>,
    pub slots: Vec<crate::smbios::Slot>,
    /// The motherboard, and the firmware's version.
    pub board: (String, String),
    /// Path, bytes used and bytes set aside.
    pub page_files: Vec<(String, u64, u64)>,
    /// Network card name and its link speed in bits a second.
    pub links: Vec<(String, u64)>,
    /// Drive such as `C:\`, its model and how it is connected.
    pub drives: Vec<(String, String, &'static str)>,
    /// Graphics clocks and the slot the card sits in.
    pub gpu: Vec<(&'static str, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct Machine {
    pub cpu_name: String,
    /// Percent, one per thread.
    pub threads: Vec<f32>,
    pub cores: usize,
    pub mhz: u64,
    pub uptime: u64,
    pub ram_used: u64,
    pub ram_total: u64,
    pub ram_free: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub disks: Vec<Disk>,
    pub adapters: Vec<Adapter>,
    /// The graphics card's own sensors.
    pub gpu_temperature: Option<f32>,
    pub gpu_power: Option<f32>,
    pub gpu_fan: Option<u32>,
    /// The warmest board sensor. Not the processor's core sensors.
    pub board_temperature: Option<f32>,
    pub memory: Option<Memory>,
    /// Bytes on the modified, standby and free lists.
    pub lists: Option<(u64, u64, u64)>,
    pub battery: Option<Battery>,
    /// Percent of the processor spent inside Windows.
    pub kernel: Option<f32>,
    /// The processor package's power, where the PC has a meter for it.
    pub power_watts: Option<f32>,
    /// Percent of the time in the idle states C1, C2 and C3.
    pub idle_states: Option<[f32; 3]>,
    /// Hardware questions not asked, because asking once ended in a crash.
    pub skipped: Vec<String>,
    /// One per thread when the PC mixes core types, otherwise empty.
    pub efficient: Vec<bool>,
    /// Turning fans by the monitoring chip's numbering, and the chip.
    pub fans: Vec<(usize, u32)>,
    pub fan_chip: String,
    /// Memory timings by channel, where they can be read.
    pub timings: Vec<(u32, crate::board::Timings)>,
    /// Degrees of each memory module that has its own sensor, by slot.
    pub dimm_temps: Vec<(u32, f32)>,
    /// Degrees of each core (Intel) or chiplet (AMD), in order.
    pub core_temps: Vec<f32>,
    /// The package power limits the processor is set to.
    pub power_limits: Option<crate::thermal::PowerLimits>,
}

pub struct Extra {
    disks: Option<Disks>,
}

impl Default for Extra {
    fn default() -> Self {
        Self::new()
    }
}

impl Extra {
    pub fn new() -> Self {
        Self {
            disks: Disks::new_with_refreshed_list().ok(),
        }
    }

    /// `seconds` is the time since the last call.
    pub fn read(
        &mut self,
        system: &mut System,
        networks: Option<&Networks>,
        seconds: f64,
    ) -> Machine {
        system.refresh_cpu_all();
        let per_second = |bytes: u64| (bytes as f64 / seconds.max(0.001)) as u64;
        let mut machine = Machine {
            cpu_name: system
                .cpus()
                .first()
                .map_or_else(String::new, |c| c.brand().trim().to_owned()),
            threads: system.cpus().iter().map(|c| c.usage()).collect(),
            cores: System::physical_core_count().unwrap_or(0),
            mhz: system.cpus().first().map_or(0, |c| c.frequency()),
            uptime: System::uptime().unwrap_or(0),
            ram_used: system.used_memory(),
            ram_total: system.total_memory(),
            ram_free: system.available_memory(),
            swap_used: system.used_swap(),
            swap_total: system.total_swap(),
            ..Machine::default()
        };
        if let Some(disks) = &mut self.disks {
            disks.refresh(true);
            machine.disks = disks
                .iter()
                .map(|d| {
                    let usage = d.usage();
                    Disk {
                        name: d.name().to_string_lossy().into_owned(),
                        mount: d.mount_point().to_string_lossy().into_owned(),
                        kind: match d.kind() {
                            sysinfo::DiskKind::SSD => "SSD",
                            sysinfo::DiskKind::HDD => "Hard disk",
                            _ => "Disk",
                        },
                        total: d.total_space(),
                        free: d.available_space(),
                        read: per_second(usage.read_bytes),
                        write: per_second(usage.written_bytes),
                        temperature: None,
                        active: None,
                        response: None,
                        health: None,
                    }
                })
                .collect();
        }
        if let Some(networks) = networks {
            machine.adapters = networks
                .iter()
                .map(|(name, n)| Adapter {
                    name: name.to_string_lossy().into_owned(),
                    mac: n.mac_address().to_string(),
                    addresses: n.ip_networks().iter().map(|a| a.addr.to_string()).collect(),
                    down: per_second(n.received()),
                    up: per_second(n.transmitted()),
                    received: n.total_received(),
                    sent: n.total_transmitted(),
                })
                .filter(|a| a.received + a.sent > 0)
                .collect();
            machine
                .adapters
                .sort_by_key(|a| std::cmp::Reverse(a.received + a.sent));
        }
        machine
    }
}

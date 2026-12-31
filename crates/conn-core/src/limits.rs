//! What you can ask of an app, and the floor under every request.

/// Index into the six Windows priority classes.
pub const PRIORITIES: [&str; 6] = [
    "Low",
    "Below normal",
    "Normal",
    "Above normal",
    "High",
    "Realtime",
];
pub const NORMAL: usize = 2;
pub const BELOW_NORMAL: usize = 1;
pub const HIGH: usize = 4;
pub const REALTIME: usize = 5;

/// GPU order choices, with the Windows class each one means.
pub const GPU_PRIORITIES: [&str; 3] = ["Low", "Normal", "High"];
pub const GPU_CLASSES: [i32; 3] = [0, 2, 4];
pub const GPU_LOW: usize = 0;
pub const GPU_NORMAL: usize = 1;
pub const GPU_HIGH: usize = 2;

/// A single app may go this low.
pub const CPU_FLOOR: u32 = 1;
/// Limits put on all other apps may not go below this for any of them.
pub const OTHERS_CPU_FLOOR: u32 = 10;
pub const RAM_FLOOR: u64 = 256 * 1024 * 1024;
/// The most memory one app can be made to keep in RAM.
pub const KEEP_TOP: u64 = 8 * 1024 * 1024 * 1024;
/// The least and most a graphics limit can hold an app to, percent of the card.
pub const GPU_CAP_FLOOR: u32 = 10;
pub const GPU_CAP_TOP: u32 = 95;
pub const FPS_FLOOR: u32 = 20;
pub const FPS_TOP: u32 = 240;
pub const UPLOAD_FLOOR: u64 = 16 * 1024;

/// Everything starts neutral: a neutral value is never written to the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Share of the whole PC, percent. 100 is no cap.
    pub cpu: u32,
    /// Cores to run on, one bit each. 0 is all of them.
    pub cores: u64,
    pub priority: usize,
    /// Index into [`GPU_PRIORITIES`].
    pub gpu: usize,
    pub efficiency: bool,
    pub ram_low: bool,
    pub disk_low: bool,
    /// Most RAM each of its processes keeps loaded.
    pub ram_loaded: Option<u64>,
    /// Most memory each of its processes may reserve.
    pub ram_total: Option<u64>,
    /// Memory the whole app is to keep in RAM, whatever else wants it.
    pub ram_keep: Option<u64>,
    pub fps: Option<u32>,
    /// Most of the graphics card the app may use, percent. Held by pausing it
    /// in short bursts.
    pub gpu_cap: Option<u32>,
    /// Bytes per second.
    pub upload: Option<u64>,
    pub paused: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            cpu: 100,
            cores: 0,
            priority: NORMAL,
            gpu: GPU_NORMAL,
            efficiency: false,
            ram_low: false,
            disk_low: false,
            ram_loaded: None,
            ram_total: None,
            ram_keep: None,
            fps: None,
            gpu_cap: None,
            upload: None,
            paused: false,
        }
    }
}

impl Limits {
    pub fn is_neutral(&self) -> bool {
        *self == Self::default()
    }

    /// Changes that can crash or freeze something.
    pub fn is_dangerous(&self) -> bool {
        self.paused
            || self.gpu_cap.is_some()
            || self.ram_total.is_some()
            || self.ram_loaded.is_some()
            || self.ram_keep.is_some()
            || self.priority == REALTIME
    }

    pub fn needs_job(&self) -> bool {
        self.cpu < 100 || self.ram_total.is_some() || self.upload.is_some()
    }

    /// Short words for the changes, empty when neutral.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.paused {
            parts.push("Paused".to_owned());
        }
        if self.cpu < 100 {
            parts.push(format!("CPU {}%", self.cpu));
        }
        if self.cores != 0 {
            parts.push(format!("{} cores", self.cores.count_ones()));
        }
        if self.priority != NORMAL {
            parts.push(format!("{} priority", PRIORITIES[self.priority]));
        }
        if self.gpu != GPU_NORMAL {
            parts.push(format!("{} GPU priority", GPU_PRIORITIES[self.gpu]));
        }
        if self.efficiency {
            parts.push("Efficiency".to_owned());
        }
        if self.ram_loaded.is_some() || self.ram_total.is_some() {
            parts.push("RAM cap".to_owned());
        }
        if let Some(keep) = self.ram_keep {
            parts.push(format!("Keeps {} MB", keep / (1024 * 1024)));
        }
        if self.ram_low {
            parts.push("Low RAM priority".to_owned());
        }
        if self.disk_low {
            parts.push("Low disk priority".to_owned());
        }
        if let Some(fps) = self.fps {
            parts.push(format!("{fps} fps"));
        }
        if let Some(cap) = self.gpu_cap {
            parts.push(format!("GPU limit {cap}%"));
        }
        if self.upload.is_some() {
            parts.push("Upload cap".to_owned());
        }
        parts.join(", ")
    }

    /// Pull every value back inside the safety floor.
    pub fn clamped(mut self, others: bool, logical_cores: usize) -> Self {
        let floor = if others { OTHERS_CPU_FLOOR } else { CPU_FLOOR };
        self.cpu = self.cpu.clamp(floor, 100);
        let all = if logical_cores >= 64 {
            u64::MAX
        } else {
            (1u64 << logical_cores) - 1
        };
        self.cores &= all;
        if self.cores == all {
            self.cores = 0;
        }
        self.priority = self.priority.min(REALTIME);
        self.gpu = self.gpu.min(GPU_HIGH);
        if others {
            // Realtime for everything would starve Windows.
            self.priority = self.priority.min(HIGH);
            self.paused = false;
        }
        self.ram_loaded = self.ram_loaded.map(|b| b.max(RAM_FLOOR));
        self.ram_total = self.ram_total.map(|b| b.max(RAM_FLOOR));
        // Pages kept for one app are taken from everything else.
        self.ram_keep = self.ram_keep.map(|b| b.clamp(RAM_FLOOR, KEEP_TOP));
        if others {
            self.ram_keep = None;
        }
        self.fps = self.fps.map(|f| f.clamp(FPS_FLOOR, FPS_TOP));
        self.upload = self.upload.map(|u| u.max(UPLOAD_FLOOR));
        self.gpu_cap = self.gpu_cap.map(|c| c.clamp(GPU_CAP_FLOOR, GPU_CAP_TOP));
        self
    }

    /// What "Give all" puts on every other app.
    pub fn others_for_give_all() -> Self {
        Self {
            cpu: 15,
            priority: BELOW_NORMAL,
            gpu: GPU_LOW,
            efficiency: true,
            ram_low: true,
            disk_low: true,
            ..Self::default()
        }
    }

    /// What "Give all" puts on the chosen app.
    pub fn chosen_for_give_all() -> Self {
        Self {
            priority: HIGH,
            gpu: GPU_HIGH,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_by_default() {
        assert!(Limits::default().is_neutral());
        assert!(Limits::default().summary().is_empty());
        assert!(!Limits::default().is_dangerous());
    }

    #[test]
    fn floors_hold() {
        let low = Limits {
            cpu: 0,
            ram_total: Some(1),
            fps: Some(1),
            ..Limits::default()
        };
        let one = low.clone().clamped(false, 8);
        assert_eq!(one.cpu, 1);
        assert_eq!(one.ram_total, Some(RAM_FLOOR));
        assert_eq!(one.fps, Some(FPS_FLOOR));
        assert_eq!(low.clamped(true, 8).cpu, OTHERS_CPU_FLOOR);
    }

    #[test]
    fn all_cores_is_neutral() {
        let l = Limits {
            cores: 0xFF,
            ..Limits::default()
        };
        assert_eq!(l.clamped(false, 8).cores, 0);
    }

    #[test]
    fn others_cannot_be_paused_or_realtime() {
        let l = Limits {
            paused: true,
            priority: REALTIME,
            ..Limits::default()
        }
        .clamped(true, 8);
        assert!(!l.paused);
        assert_eq!(l.priority, HIGH);
    }
}

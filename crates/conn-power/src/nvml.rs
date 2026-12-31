//! The graphics card's power limit, through NVIDIA's own management library.
//! It can only be lowered: the default is the highest value Conn will write.

use std::ffi::c_void;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{PCSTR, s, w};

type Device = *mut c_void;

/// Power limits in milliwatts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerRange {
    pub min: u32,
    pub default: u32,
    pub max: u32,
    pub now: u32,
}

impl PowerRange {
    /// The value Conn writes when asked for `wanted`: never above the default.
    pub fn allowed(&self, wanted: u32) -> u32 {
        wanted.min(self.default).max(self.min)
    }
}

struct Card {
    library: HMODULE,
    device: Device,
}

impl Card {
    fn open() -> Option<Self> {
        // SAFETY: loads NVIDIA's own library from the Windows system folder only.
        let library =
            unsafe { LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()?;
        let mut card = Self {
            library,
            device: std::ptr::null_mut(),
        };
        // SAFETY: the signatures are those of NVIDIA's published header.
        unsafe {
            let init: unsafe extern "C" fn() -> i32 =
                std::mem::transmute(card.find(s!("nvmlInit_v2"))?);
            if init() != 0 {
                return None;
            }
            let first: unsafe extern "C" fn(u32, *mut Device) -> i32 =
                std::mem::transmute(card.find(s!("nvmlDeviceGetHandleByIndex_v2"))?);
            if first(0, &mut card.device) != 0 {
                return None;
            }
        }
        Some(card)
    }

    fn find(&self, name: PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
        // SAFETY: the library stays loaded and the name is a constant.
        unsafe { GetProcAddress(self.library, name) }
    }

    fn read(&self, name: PCSTR) -> Option<u32> {
        let mut value = 0;
        // SAFETY: this shape takes a device and one output number.
        let status = unsafe {
            let get: unsafe extern "C" fn(Device, *mut u32) -> i32 =
                std::mem::transmute(self.find(name)?);
            get(self.device, &mut value)
        };
        (status == 0).then_some(value)
    }

    fn range(&self) -> Option<PowerRange> {
        let (mut min, mut max) = (0, 0);
        // SAFETY: a device and two output numbers.
        let status = unsafe {
            let get: unsafe extern "C" fn(Device, *mut u32, *mut u32) -> i32 =
                std::mem::transmute(self.find(s!("nvmlDeviceGetPowerManagementLimitConstraints"))?);
            get(self.device, &mut min, &mut max)
        };
        (status == 0).then_some(())?;
        Some(PowerRange {
            min,
            max,
            default: self.read(s!("nvmlDeviceGetPowerManagementDefaultLimit"))?,
            now: self.read(s!("nvmlDeviceGetPowerManagementLimit"))?,
        })
    }

    fn write(&self, value: u32) -> Result<(), String> {
        // SAFETY: a device and the new limit.
        let status = unsafe {
            let set: unsafe extern "C" fn(Device, u32) -> i32 = std::mem::transmute(
                self.find(s!("nvmlDeviceSetPowerManagementLimit"))
                    .ok_or("This driver cannot set a power limit")?,
            );
            set(self.device, value)
        };
        match status {
            0 => Ok(()),
            3 => Err("This card does not allow its power limit to change".to_owned()),
            4 => Err("The power limit needs administrator rights".to_owned()),
            n => Err(format!("NVIDIA refused the power limit (error {n})")),
        }
    }
}

/// Clocks and the slot the first NVIDIA card sits in, as words to show.
pub fn details() -> Vec<(&'static str, String)> {
    let Some(card) = Card::open() else {
        return Vec::new();
    };
    let clock = |kind: u32| {
        let mut value = 0;
        // SAFETY: a device, which clock, and one output number.
        let status = unsafe {
            let get: unsafe extern "C" fn(Device, u32, *mut u32) -> i32 =
                std::mem::transmute(card.find(s!("nvmlDeviceGetClockInfo"))?);
            get(card.device, kind, &mut value)
        };
        (status == 0).then(|| format!("{value} MHz"))
    };
    let mut found = Vec::new();
    // 0 is the graphics clock and 2 the memory clock.
    found.extend(clock(0).map(|v| ("Core clock", v)));
    found.extend(clock(2).map(|v| ("Memory clock", v)));
    let generation = card.read(s!("nvmlDeviceGetCurrPcieLinkGeneration"));
    let width = card.read(s!("nvmlDeviceGetCurrPcieLinkWidth"));
    if let (Some(generation), Some(width)) = (generation, width) {
        found.push(("PCI Express", format!("Gen {generation} x{width}")));
    }
    found
}

/// The graphics clock right now, in MHz.
pub fn clock() -> Option<u32> {
    let card = Card::open()?;
    let mut value = 0;
    // SAFETY: a device, which clock (0 is graphics), and one output number.
    let status = unsafe {
        let get: unsafe extern "C" fn(Device, u32, *mut u32) -> i32 =
            std::mem::transmute(card.find(s!("nvmlDeviceGetClockInfo"))?);
        get(card.device, 0, &mut value)
    };
    (status == 0).then_some(value)
}

/// The first NVIDIA card's limits, or `None` if it has none to set.
pub fn range() -> Option<PowerRange> {
    Card::open()?.range()
}

/// What the card draws right now, in milliwatts.
pub fn draw() -> Option<u32> {
    Card::open()?.read(s!("nvmlDeviceGetPowerUsage"))
}

/// Lower the limit, or put it back to the default.
pub fn set(wanted: u32) -> Result<(), String> {
    let card = Card::open().ok_or("No NVIDIA card answered")?;
    let range = card.range().ok_or("This card has no power limit to set")?;
    card.write(range.allowed(wanted))
}

/// Put back the value that was on before Conn, which the user may have chosen
/// with another program.
pub fn restore(before: u32) -> Result<(), String> {
    let card = Card::open().ok_or("No NVIDIA card answered")?;
    let range = card.range().ok_or("This card has no power limit to set")?;
    card.write(before.clamp(range.min, range.max))
}

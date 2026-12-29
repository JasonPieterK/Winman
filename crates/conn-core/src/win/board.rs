//! Fan speeds and memory timings, through the PawnIO driver. Both only read.
//!
//! A monitoring chip is reached through a pair of ports: one says which
//! register, the other gives its value. Choosing a register is therefore a
//! write to the first port, and nothing else is ever written.

use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::core::{PCWSTR, w};

use crate::board::{self, Chip, Timings};
use crate::thermal::Sensor;
use crate::win::pawn::Module;

/// A lock other hardware tools share, so two never talk to a chip at once.
struct Shared(HANDLE);

struct Held<'a>(&'a Shared);

impl Shared {
    fn named(name: PCWSTR) -> Option<Self> {
        // SAFETY: a constant name.
        unsafe { CreateMutexW(None, false, name) }.ok().map(Self)
    }

    fn take(&self) -> Option<Held<'_>> {
        // SAFETY: the mutex is open.
        let waited = unsafe { WaitForSingleObject(self.0, 100) };
        (waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED).then(|| Held(self))
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        // SAFETY: we hold it.
        let _ = unsafe { ReleaseMutex(self.0.0) };
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: opened by us, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn out(module: &Module, port: u16, value: u8) -> Option<()> {
    module
        .call(
            "ioctl_pio_outb",
            &[u64::from(port), u64::from(value)],
            &mut [],
        )
        .then_some(())
}

fn input(module: &Module, port: u16) -> Option<u8> {
    let mut answer = [0u64];
    module
        .call("ioctl_pio_inb", &[u64::from(port)], &mut answer)
        .then_some(answer[0] as u8)
}

fn config(module: &Module, register: u8) -> Option<u8> {
    let mut answer = [0u64];
    module
        .call("ioctl_superio_inb", &[u64::from(register)], &mut answer)
        .then_some(answer[0] as u8)
}

fn choose(module: &Module, register: u8, value: u8) -> Option<()> {
    module
        .call(
            "ioctl_superio_outb",
            &[u64::from(register), u64::from(value)],
            &mut [],
        )
        .then_some(())
}

struct Monitor {
    chip: Chip,
    /// The first port of the chip's readings.
    base: u16,
}

/// The fans a monitoring chip counts.
pub struct Fans {
    module: Module,
    bus: Shared,
    monitor: Monitor,
}

// SAFETY: the handles are only used by the thread that owns this value at the time.
unsafe impl Send for Fans {}

/// The id of the chip behind the chosen port pair, once it was woken with
/// `key` written to `port`.
fn wake(module: &Module, port: u16, key: &[u8]) -> Option<u16> {
    for byte in key {
        out(module, port, *byte)?;
    }
    Some(u16::from_be_bytes([
        config(module, 0x20)?,
        config(module, 0x21)?,
    ]))
}

/// Where the chip's readings are: logical device `number`, registers 0x60.
fn base_of(module: &Module, number: u8) -> Option<u16> {
    choose(module, 0x07, number)?;
    let read = || Some(u16::from_be_bytes([config(module, 0x60)?, config(module, 0x61)?]) & 0xFFF8);
    let base = read()?;
    // It must be a real port and stay the same.
    (base >= 0x100 && base != 0xFFF8 && read()? == base).then_some(base)
}

fn find(module: &Module) -> Option<Monitor> {
    for (slot, port) in [(0u64, 0x2Eu16), (1, 0x4E)] {
        if !module.call("ioctl_select_slot", &[slot], &mut []) {
            continue;
        }
        // Nuvoton wakes to 87 87 and sleeps again on AA.
        if let Some(id) = wake(module, port, &[0x87, 0x87]) {
            let found = match board::chip(id) {
                Some(chip @ Chip::Nuvoton(_)) => base_of(module, 0x0B).and_then(|base| {
                    module
                        .call("ioctl_find_bars", &[], &mut [])
                        .then_some(Monitor { chip, base })
                }),
                _ => None,
            };
            let _ = out(module, port, 0xAA);
            if found.is_some() {
                return found;
            }
        }
        // ITE has its own wake words, and sleeps on register 2.
        let last = if port == 0x2E { 0x55 } else { 0xAA };
        if let Some(id) = wake(module, port, &[0x87, 0x01, 0x55, last])
            && board::chip(id) == Some(Chip::Ite)
        {
            let found = base_of(module, 0x04).and_then(|base| {
                module
                    .call("ioctl_find_bars", &[], &mut [])
                    .then_some(Monitor {
                        chip: Chip::Ite,
                        base,
                    })
            });
            let _ = choose(module, 0x02, 0x02);
            if found.is_some() {
                return found;
            }
        }
    }
    None
}

impl Fans {
    pub fn open(folders: &[PathBuf]) -> Result<Self, Sensor> {
        let module = Module::load("LpcIO.bin", folders)?;
        let bus = Shared::named(w!(r"Global\Access_ISABUS.HTP.Method")).ok_or(Sensor::Refused)?;
        let monitor = {
            let _held = bus.take().ok_or(Sensor::Refused)?;
            find(&module).ok_or(Sensor::Unsupported)?
        };
        Ok(Self {
            module,
            bus,
            monitor,
        })
    }

    pub fn chip(&self) -> String {
        match self.monitor.chip {
            Chip::Nuvoton(name) => name.to_owned(),
            Chip::Ite => "ITE".to_owned(),
        }
    }

    /// Turns a minute of every fan that is turning, by the chip's numbering.
    pub fn read(&self) -> Vec<(usize, u32)> {
        let Some(_held) = self.bus.take() else {
            return Vec::new();
        };
        let (index, data) = (self.monitor.base + 5, self.monitor.base + 6);
        let register = |number: u8| {
            out(&self.module, index, number)?;
            input(&self.module, data)
        };
        match self.monitor.chip {
            Chip::Nuvoton(_) => {
                // Register 0x4E chooses the bank; leave it as it was found.
                let Some(before) = register(0x4E) else {
                    return Vec::new();
                };
                let banked = |at: u16| {
                    out(&self.module, index, 0x4E)?;
                    out(&self.module, data, (at >> 8) as u8)?;
                    register(at as u8)
                };
                let found = board::NUVOTON_FANS
                    .iter()
                    .enumerate()
                    .filter_map(|(i, at)| {
                        let rpm = board::nuvoton_rpm(banked(*at)?, banked(*at + 1)?)?;
                        Some((i + 1, rpm))
                    })
                    .collect();
                if out(&self.module, index, 0x4E).is_some() {
                    let _ = out(&self.module, data, before);
                }
                found
            }
            Chip::Ite => board::ITE_FANS
                .iter()
                .enumerate()
                .filter_map(|(i, (low, high))| {
                    let rpm = board::ite_rpm(register(*high)?, register(*low)?)?;
                    Some((i + 1, rpm))
                })
                .collect(),
        }
    }
}

/// The memory timings of an AMD Ryzen with DDR4, checked against the speed
/// the firmware reports.
pub fn timings(folders: &[PathBuf], firmware_speed: u32) -> Result<Vec<(u32, Timings)>, Sensor> {
    let module = Module::load("AMDFamily17.bin", folders)?;
    let bus = Shared::named(w!(r"Global\Access_PCI")).ok_or(Sensor::Refused)?;
    let _held = bus.take().ok_or(Sensor::Refused)?;
    let found: Vec<(u32, Timings)> = (0..4)
        .filter_map(|channel| {
            let t = board::zen_ddr4(channel, |address| {
                let mut answer = [0u64];
                module
                    .call("ioctl_read_smn", &[u64::from(address)], &mut answer)
                    .then_some(answer[0] as u32)
            })?;
            board::believable(&t, firmware_speed).then_some((channel, t))
        })
        .collect();
    if found.is_empty() {
        Err(Sensor::Unsupported)
    } else {
        Ok(found)
    }
}

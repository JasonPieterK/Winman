//! The processor temperature, through the PawnIO driver when the user installed
//! it. Conn brings no driver of its own: PawnIO is a signed driver from its own
//! author, and it only runs modules that author signed.

use std::path::PathBuf;

use windows::Win32::Foundation::{
    CloseHandle, E_ACCESSDENIED, GENERIC_READ, GENERIC_WRITE, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentThread, ReleaseMutex, SetThreadAffinityMask, WaitForSingleObject,
};
use windows::core::w;

use crate::thermal::{self, Sensor};

const LOAD_BINARY: u32 = 0xA1B2_2084;
const EXECUTE: u32 = 0xA1B2_2104;

enum Maker {
    Intel,
    Amd,
}

pub struct Cpu {
    device: Module,
    maker: Maker,
    /// AMD's register pair is shared with other hardware tools.
    pci: Option<HANDLE>,
}

// SAFETY: the handles are only used by the thread that owns this value at the time.
unsafe impl Send for Cpu {}

impl Drop for Cpu {
    fn drop(&mut self) {
        if let Some(pci) = self.pci {
            // SAFETY: opened by us, closed once.
            let _ = unsafe { CloseHandle(pci) };
        }
    }
}

/// Call one function of the loaded module: `arguments` in, `answers` out.
/// True only when the driver filled every answer.
fn call(device: HANDLE, name: &str, arguments: &[u64], answers: &mut [u64]) -> bool {
    // A 32 byte function name, then the arguments.
    let mut input = vec![0u8; 32 + arguments.len() * 8];
    input[..name.len()].copy_from_slice(name.as_bytes());
    for (to, from) in input[32..].chunks_mut(8).zip(arguments) {
        to.copy_from_slice(&from.to_le_bytes());
    }
    let room = std::mem::size_of_val(answers) as u32;
    let mut written = 0;
    // SAFETY: both buffers are as long as the sizes given.
    let done = unsafe {
        DeviceIoControl(
            device,
            EXECUTE,
            Some(input.as_ptr().cast()),
            input.len() as u32,
            (room > 0).then_some(answers.as_mut_ptr().cast()),
            room,
            Some(&mut written),
            None,
        )
    };
    done.is_ok() && written == room
}

fn execute(device: HANDLE, name: &str, argument: u64) -> Option<u64> {
    let mut answer = [0u64];
    call(device, name, &[argument], &mut answer).then_some(answer[0])
}

/// One of the driver's signed modules, loaded on a handle of its own.
pub struct Module(HANDLE);

// SAFETY: the handle is only used by the thread that owns this value at the time.
unsafe impl Send for Module {}

impl Drop for Module {
    fn drop(&mut self) {
        // SAFETY: opened by us, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Module {
    /// Load the module `file`, looked for in `folders` in order.
    pub fn load(file: &str, folders: &[PathBuf]) -> Result<Self, Sensor> {
        // SAFETY: a constant path.
        let device = unsafe {
            CreateFileW(
                w!(r"\\?\GLOBALROOT\Device\PawnIO"),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .map_err(|e| {
            if e.code() == E_ACCESSDENIED {
                Sensor::NeedsAdmin
            } else {
                Sensor::NoDriver
            }
        })?;
        let module = Self(device);
        let code = folders
            .iter()
            .find_map(|folder| std::fs::read(folder.join(file)).ok())
            .ok_or(Sensor::NoModule)?;
        let mut written = 0;
        // SAFETY: the driver checks the module's signature before running it.
        unsafe {
            DeviceIoControl(
                module.0,
                LOAD_BINARY,
                Some(code.as_ptr().cast()),
                code.len() as u32,
                None,
                0,
                Some(&mut written),
                None,
            )
        }
        .map_err(|_| Sensor::Refused)?;
        Ok(module)
    }

    pub fn call(&self, name: &str, arguments: &[u64], answers: &mut [u64]) -> bool {
        call(self.0, name, arguments, answers)
    }
}

impl Cpu {
    /// `vendor` is the processor's maker string. The module is looked for in
    /// `folders`, in order.
    pub fn open(vendor: &str, folders: &[PathBuf]) -> Result<Self, Sensor> {
        let (maker, module) = match vendor {
            "GenuineIntel" => (Maker::Intel, "IntelMSR.bin"),
            "AuthenticAMD" => (Maker::Amd, "AMDFamily17.bin"),
            _ => return Err(Sensor::Unsupported),
        };
        let device = Module::load(module, folders)?;
        let mut sensor = Self {
            device,
            maker,
            pci: None,
        };
        if matches!(sensor.maker, Maker::Amd) {
            // SAFETY: the well known name other hardware tools use.
            sensor.pci = unsafe { CreateMutexW(None, false, w!(r"Global\Access_PCI")) }.ok();
        }
        Ok(sensor)
    }

    /// Each core's temperature on Intel, asked on the core itself, or each
    /// chiplet's on AMD. `cores` holds one logical processor per core.
    pub fn parts(&mut self, cores: &[usize]) -> Vec<f32> {
        match self.maker {
            Maker::Intel => {
                let Some(target) = execute(self.device.0, "ioctl_read_msr", 0x1A2) else {
                    return Vec::new();
                };
                cores
                    .iter()
                    .filter_map(|&mask| {
                        // SAFETY: moves only this thread, and puts it back.
                        let before = unsafe { SetThreadAffinityMask(GetCurrentThread(), mask) };
                        if before == 0 {
                            return None;
                        }
                        let status = execute(self.device.0, "ioctl_read_msr", 0x19C);
                        // SAFETY: the mask it had.
                        unsafe { SetThreadAffinityMask(GetCurrentThread(), before) };
                        thermal::intel_core(target, status?)
                    })
                    .collect()
            }
            Maker::Amd => {
                let Some(start) = thermal::processor().and_then(|(f, m)| thermal::ccd_start(f, m))
                else {
                    return Vec::new();
                };
                self.locked(|device| {
                    (0..8)
                        .filter_map(|ccd| {
                            let register = u64::from(start + 4 * ccd);
                            thermal::amd_ccd(execute(device, "ioctl_read_smn", register)?)
                        })
                        .collect()
                })
                .unwrap_or_default()
            }
        }
    }

    /// The package power limits. Only Intel says them.
    pub fn limits(&self) -> Option<thermal::PowerLimits> {
        if !matches!(self.maker, Maker::Intel) {
            return None;
        }
        let read = |msr| execute(self.device.0, "ioctl_read_msr", msr);
        thermal::intel_limits(read(0x606)?, read(0x610)?, read(0x614)?)
    }

    /// Run `ask` while holding the lock other tools share for this bus.
    fn locked<T>(&self, ask: impl FnOnce(HANDLE) -> T) -> Option<T> {
        let pci = self.pci?;
        // SAFETY: the mutex is open; it is released below when taken.
        let waited = unsafe { WaitForSingleObject(pci, 50) };
        if waited != WAIT_OBJECT_0 && waited != WAIT_ABANDONED {
            return None;
        }
        let answer = ask(self.device.0);
        // SAFETY: we hold it.
        let _ = unsafe { ReleaseMutex(pci) };
        Some(answer)
    }

    /// The package temperature in Celsius.
    pub fn read(&mut self) -> Option<f32> {
        match self.maker {
            Maker::Intel => {
                let target = execute(self.device.0, "ioctl_read_msr", 0x1A2)?;
                let status = execute(self.device.0, "ioctl_read_msr", 0x1B1)?;
                thermal::intel(target, status)
            }
            Maker::Amd => {
                thermal::amd(self.locked(|device| execute(device, "ioctl_read_smn", 0x0005_9800))??)
            }
        }
    }
}

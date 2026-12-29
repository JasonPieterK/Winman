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
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::core::w;

use crate::thermal::{self, Sensor};

const LOAD_BINARY: u32 = 0xA1B2_2084;
const EXECUTE: u32 = 0xA1B2_2104;

enum Maker {
    Intel,
    Amd,
}

pub struct Cpu {
    device: HANDLE,
    maker: Maker,
    /// AMD's register pair is shared with other hardware tools.
    pci: Option<HANDLE>,
}

// SAFETY: the handles are only used by the thread that owns this value at the time.
unsafe impl Send for Cpu {}

impl Drop for Cpu {
    fn drop(&mut self) {
        // SAFETY: both were opened by us and are closed once.
        unsafe {
            let _ = CloseHandle(self.device);
            if let Some(pci) = self.pci {
                let _ = CloseHandle(pci);
            }
        }
    }
}

/// Call one function of the loaded module.
fn execute(device: HANDLE, name: &str, argument: u64) -> Option<u64> {
    // A 32 byte function name, then the arguments.
    let mut input = [0u8; 40];
    input[..name.len()].copy_from_slice(name.as_bytes());
    input[32..].copy_from_slice(&argument.to_le_bytes());
    let mut output = 0u64;
    let mut written = 0;
    // SAFETY: both buffers are as long as the sizes given.
    unsafe {
        DeviceIoControl(
            device,
            EXECUTE,
            Some(input.as_ptr().cast()),
            input.len() as u32,
            Some((&raw mut output).cast()),
            8,
            Some(&mut written),
            None,
        )
    }
    .ok()?;
    (written == 8).then_some(output)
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
        let mut sensor = Self {
            device,
            maker,
            pci: None,
        };
        let code = folders
            .iter()
            .find_map(|folder| std::fs::read(folder.join(module)).ok())
            .ok_or(Sensor::NoModule)?;
        let mut written = 0;
        // SAFETY: the driver checks the module's signature before running it.
        unsafe {
            DeviceIoControl(
                sensor.device,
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
        if matches!(sensor.maker, Maker::Amd) {
            // SAFETY: the well known name other hardware tools use.
            sensor.pci = unsafe { CreateMutexW(None, false, w!(r"Global\Access_PCI")) }.ok();
        }
        Ok(sensor)
    }

    /// The package temperature in Celsius.
    pub fn read(&mut self) -> Option<f32> {
        match self.maker {
            Maker::Intel => {
                let target = execute(self.device, "ioctl_read_msr", 0x1A2)?;
                let status = execute(self.device, "ioctl_read_msr", 0x1B1)?;
                thermal::intel(target, status)
            }
            Maker::Amd => {
                let pci = self.pci?;
                // SAFETY: the mutex is open; it is released below when taken.
                let waited = unsafe { WaitForSingleObject(pci, 50) };
                if waited != WAIT_OBJECT_0 && waited != WAIT_ABANDONED {
                    return None;
                }
                let value = execute(self.device, "ioctl_read_smn", 0x0005_9800);
                // SAFETY: we hold it.
                let _ = unsafe { ReleaseMutex(pci) };
                thermal::amd(value?)
            }
        }
    }
}

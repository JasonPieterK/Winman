//! Counting the frames each program shows, from Windows' own events, as
//! frame counters do. The game is never opened, hooked or changed.

use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::System::Diagnostics::Etw::{EVENT_HEADER_FLAG_32_BIT_HEADER, EVENT_RECORD};
use windows::core::GUID;

use crate::frames::{Frames, Source};
use crate::win::etw::Session;

/// Microsoft-Windows-DXGI: Direct3D 10, 11 and 12.
const DXGI: GUID = GUID::from_u128(0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9);
/// Microsoft-Windows-D3D9.
const D3D9: GUID = GUID::from_u128(0x783ACA0A_790E_4D7F_8451_AA850511C6B9);
/// Microsoft-Windows-DxgKrnl: every program, Vulkan and OpenGL too.
const KERNEL: GUID = GUID::from_u128(0x802EC45A_1E99_4B83_9920_87C98277BA9D);
/// The kernel's keyword for showing frames.
const KERNEL_PRESENT: u64 = 0x0800_0000;

type Seen = Mutex<Frames>;

unsafe extern "system" fn each(record: *mut EVENT_RECORD) {
    // SAFETY: Windows passes a valid record for the length of the call, and
    // the context is the frames that outlive the reading thread.
    unsafe {
        let record = &*record;
        let header = &record.EventHeader;
        let source = match (header.ProviderId, header.EventDescriptor.Id) {
            // Present, and present with overlay planes.
            (DXGI, 42 | 55) | (D3D9, 1) => Source::Program,
            (KERNEL, 184) => Source::Kernel,
            _ => return,
        };
        let mut chain = 0u64;
        if source == Source::Program && !record.UserData.is_null() {
            // The event starts with the swap chain, then the flags.
            let wide = if u32::from(header.Flags) & EVENT_HEADER_FLAG_32_BIT_HEADER != 0 {
                4
            } else {
                8
            };
            let data = std::slice::from_raw_parts(
                record.UserData.cast::<u8>(),
                record.UserDataLength as usize,
            );
            if data.len() >= wide + 4 {
                let mut bytes = [0u8; 8];
                bytes[..wide].copy_from_slice(&data[..wide]);
                chain = u64::from_le_bytes(bytes);
                // A test present shows nothing.
                if header.ProviderId == DXGI && data[wide] & 1 != 0 {
                    return;
                }
            }
        }
        let seen = &*(record.UserContext as *const Seen);
        seen.lock().unwrap_or_else(PoisonError::into_inner).add(
            header.ProcessId,
            source,
            chain,
            header.TimeStamp,
        );
    }
}

pub struct PresentTrace {
    _session: Session,
    seen: Arc<Seen>,
}

impl PresentTrace {
    pub fn start(name: &str) -> Result<Self, String> {
        let seen: Arc<Seen> = Arc::default();
        let session = Session::start(
            name,
            "frames",
            &[(DXGI, 0), (D3D9, 0), (KERNEL, KERNEL_PRESENT)],
            each,
            seen.clone(),
        )?;
        Ok(Self {
            _session: session,
            seen,
        })
    }

    /// The frames since the last call.
    pub fn take(&self) -> Frames {
        std::mem::take(&mut *self.seen.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

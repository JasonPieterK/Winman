//! Counting each program's network bytes with Windows' own event tracing.
//! Only an administrator, or Conn's background service, may start it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::System::Diagnostics::Etw::EVENT_RECORD;
use windows::core::GUID;

use crate::netuse::{self, Traffic};
use crate::win::etw::{self, Session};

/// Microsoft-Windows-Kernel-Network.
const PROVIDER: GUID = GUID::from_u128(0x7DD42A49_5329_4832_8DFD_43D979153A88);

type Totals = Mutex<HashMap<u32, Traffic>>;

pub struct NetTrace {
    _session: Session,
    totals: Arc<Totals>,
}

unsafe extern "system" fn each(record: *mut EVENT_RECORD) {
    // SAFETY: Windows passes a valid record for the length of the call, and
    // the context is the totals that outlive the reading thread.
    unsafe {
        let record = &*record;
        let totals = &*(record.UserContext as *const Totals);
        if record.UserData.is_null() {
            return;
        }
        let data = std::slice::from_raw_parts(
            record.UserData.cast::<u8>(),
            record.UserDataLength as usize,
        );
        if let Some((pid, traffic)) = netuse::parse(record.EventHeader.EventDescriptor.Id, data) {
            totals
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(pid)
                .or_default()
                .add(traffic);
        }
    }
}

impl NetTrace {
    /// `name` keeps the service's trace and the window's apart.
    pub fn start(name: &str) -> Result<Self, String> {
        let totals: Arc<Totals> = Arc::default();
        let session = Session::start(name, "network", &[(PROVIDER, 0)], each, totals.clone())?;
        Ok(Self {
            _session: session,
            totals,
        })
    }

    pub fn totals(&self) -> HashMap<u32, Traffic> {
        self.totals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Stop a trace left running under this name.
pub fn end(name: &str) {
    etw::end(name);
}

//! Counting each program's network bytes with Windows' own event tracing.
//! Only an administrator, or Conn's background service, may start it.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS};
use windows::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, EVENT_CONTROL_CODE_ENABLE_PROVIDER,
    EVENT_RECORD, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES,
    EVENT_TRACE_REAL_TIME_MODE, EnableTraceEx2, OpenTraceW, PROCESS_TRACE_MODE_EVENT_RECORD,
    PROCESS_TRACE_MODE_REAL_TIME, PROCESSTRACE_HANDLE, ProcessTrace, StartTraceW,
    TRACE_LEVEL_INFORMATION, WNODE_FLAG_TRACED_GUID,
};
use windows::core::{GUID, HSTRING, PWSTR};

use crate::netuse::{self, Traffic};

/// Microsoft-Windows-Kernel-Network.
const PROVIDER: GUID = GUID::from_u128(0x7DD42A49_5329_4832_8DFD_43D979153A88);

type Totals = Mutex<HashMap<u32, Traffic>>;

#[repr(C)]
struct Properties {
    head: EVENT_TRACE_PROPERTIES,
    name: [u16; 128],
}

impl Properties {
    fn new() -> Self {
        // SAFETY: a plain C structure for which all zeroes is valid.
        let mut all: Self = unsafe { std::mem::zeroed() };
        all.head.Wnode.BufferSize = size_of::<Self>() as u32;
        all.head.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        all.head.Wnode.ClientContext = 1;
        all.head.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        all.head.LoggerNameOffset = std::mem::offset_of!(Self, name) as u32;
        all
    }
}

pub struct NetTrace {
    session: CONTROLTRACE_HANDLE,
    name: HSTRING,
    reader: PROCESSTRACE_HANDLE,
    thread: Option<JoinHandle<()>>,
    totals: Arc<Totals>,
}

// SAFETY: the handles are plain numbers that any thread may use to stop.
unsafe impl Send for NetTrace {}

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
        let name = HSTRING::from(name);
        let mut session = CONTROLTRACE_HANDLE::default();
        let mut properties = Properties::new();
        // SAFETY: the structure has room for the name Windows copies into it.
        let mut status = unsafe { StartTraceW(&mut session, &name, &mut properties.head) };
        if status == ERROR_ALREADY_EXISTS {
            // Left over from a run that was ended.
            stop(CONTROLTRACE_HANDLE::default(), &name);
            properties = Properties::new();
            // SAFETY: as above.
            status = unsafe { StartTraceW(&mut session, &name, &mut properties.head) };
        }
        if status != ERROR_SUCCESS {
            return Err(format!(
                "Windows would not start the network trace ({})",
                status.0
            ));
        }
        // SAFETY: the session is open and the provider id is constant.
        let status = unsafe {
            EnableTraceEx2(
                session,
                &PROVIDER,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                TRACE_LEVEL_INFORMATION as u8,
                0,
                0,
                0,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            stop(session, &name);
            return Err(format!(
                "Windows would not trace the network ({})",
                status.0
            ));
        }
        let totals: Arc<Totals> = Arc::default();
        let mut wide: Vec<u16> = name.to_vec();
        wide.push(0);
        // SAFETY: all zeroes is a valid empty log file record.
        let mut log: EVENT_TRACE_LOGFILEW = unsafe { std::mem::zeroed() };
        log.LoggerName = PWSTR(wide.as_mut_ptr());
        log.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(each);
        log.Context = Arc::as_ptr(&totals) as *mut c_void;
        // SAFETY: the record and its name live for the call.
        let reader = unsafe { OpenTraceW(&mut log) };
        if reader.Value == u64::MAX {
            stop(session, &name);
            return Err("Windows would not open the network trace".to_owned());
        }
        // Keeps the totals alive for as long as records can arrive.
        let held = totals.clone();
        let thread = std::thread::spawn(move || {
            // SAFETY: the handle was just opened; this returns when the
            // session stops.
            let _ = unsafe { ProcessTrace(&[reader], None, None) };
            drop(held);
        });
        Ok(Self {
            session,
            name,
            reader,
            thread: Some(thread),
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
    stop(CONTROLTRACE_HANDLE::default(), &HSTRING::from(name));
}

fn stop(session: CONTROLTRACE_HANDLE, name: &HSTRING) {
    let mut properties = Properties::new();
    // SAFETY: the structure has room for what Windows writes back.
    let _ = unsafe {
        ControlTraceW(
            session,
            name,
            &mut properties.head,
            EVENT_TRACE_CONTROL_STOP,
        )
    };
}

impl Drop for NetTrace {
    fn drop(&mut self) {
        stop(self.session, &self.name);
        // SAFETY: closing the reader lets `ProcessTrace` return.
        let _ = unsafe { CloseTrace(self.reader) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

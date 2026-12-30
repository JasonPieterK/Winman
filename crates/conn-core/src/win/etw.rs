//! One live trace of Windows' own events, read on a thread of its own.
//! Only an administrator may start one. It reads what Windows reports and
//! never opens or changes the programs it hears about.

use std::ffi::c_void;
use std::sync::Arc;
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
        // Hand events over at least once a second.
        all.head.FlushTimer = 1;
        all.head.LoggerNameOffset = std::mem::offset_of!(Self, name) as u32;
        all
    }
}

pub(super) type Callback = unsafe extern "system" fn(*mut EVENT_RECORD);

pub(super) struct Session {
    session: CONTROLTRACE_HANDLE,
    name: HSTRING,
    reader: PROCESSTRACE_HANDLE,
    thread: Option<JoinHandle<()>>,
}

// SAFETY: the handles are plain numbers that any thread may use to stop.
unsafe impl Send for Session {}

impl Session {
    /// Listen to `providers`, each with the keywords wanted from it (0 is
    /// all). `each` gets `context` as the record's user context. `what` names
    /// the trace in messages.
    pub(super) fn start<T: Send + Sync + 'static>(
        name: &str,
        what: &str,
        providers: &[(GUID, u64)],
        each: Callback,
        context: Arc<T>,
    ) -> Result<Self, String> {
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
                "Windows would not start the {what} trace ({})",
                status.0
            ));
        }
        for (provider, keywords) in providers {
            // SAFETY: the session is open and the provider id lives for the call.
            let status = unsafe {
                EnableTraceEx2(
                    session,
                    provider,
                    EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                    TRACE_LEVEL_INFORMATION as u8,
                    *keywords,
                    0,
                    0,
                    None,
                )
            };
            if status != ERROR_SUCCESS {
                stop(session, &name);
                return Err(format!("Windows would not trace the {what} ({})", status.0));
            }
        }
        let mut wide: Vec<u16> = name.to_vec();
        wide.push(0);
        // SAFETY: all zeroes is a valid empty log file record.
        let mut log: EVENT_TRACE_LOGFILEW = unsafe { std::mem::zeroed() };
        log.LoggerName = PWSTR(wide.as_mut_ptr());
        log.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(each);
        log.Context = Arc::as_ptr(&context) as *mut c_void;
        // SAFETY: the record and its name live for the call.
        let reader = unsafe { OpenTraceW(&mut log) };
        if reader.Value == u64::MAX {
            stop(session, &name);
            return Err(format!("Windows would not open the {what} trace"));
        }
        let thread = std::thread::spawn(move || {
            // SAFETY: the handle was just opened; this returns when the
            // session stops.
            let _ = unsafe { ProcessTrace(&[reader], None, None) };
            // Held until no more records can arrive.
            drop(context);
        });
        Ok(Self {
            session,
            name,
            reader,
            thread: Some(thread),
        })
    }
}

/// Stop a trace left running under this name.
pub(super) fn end(name: &str) {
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

impl Drop for Session {
    fn drop(&mut self) {
        stop(self.session, &self.name);
        // SAFETY: closing the reader lets `ProcessTrace` return.
        let _ = unsafe { CloseTrace(self.reader) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

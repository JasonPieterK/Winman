//! What a process holds open: files, registry keys, events and the rest.
//!
//! Windows lists every handle in the system through `NtQuerySystemInformation`.
//! Each one is copied into Conn for a moment to ask what it is, then closed.
//! Nothing is read from what it points at, and nothing is changed.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Wdk::Foundation::{NtQueryObject, OBJECT_INFORMATION_CLASS};
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, STATUS_INFO_LENGTH_MISMATCH,
    UNICODE_STRING,
};
use windows::Win32::Storage::FileSystem::{
    FILE_NAME_NORMALIZED, FILE_TYPE_CHAR, FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType,
    GetFinalPathNameByHandleW,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessId, GetThreadId, OpenProcess, PROCESS_DUP_HANDLE,
};

/// `SystemExtendedHandleInformation`.
const HANDLES: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(64);
const NAME: OBJECT_INFORMATION_CLASS = OBJECT_INFORMATION_CLASS(1);
const TYPE: OBJECT_INFORMATION_CLASS = OBJECT_INFORMATION_CLASS(2);
/// A pipe can make Windows wait for ever; after this long it is left unnamed.
const PATIENCE: Duration = Duration::from_millis(300);
/// The longest the whole list may take.
const BUDGET: Duration = Duration::from_secs(8);

#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    object: usize,
    process: usize,
    handle: usize,
    access: u32,
    creator: u16,
    kind: u16,
    attributes: u32,
    reserved: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub value: usize,
    /// Windows' own word: File, Key, Event and so on.
    pub kind: String,
    /// Empty when it has none or Windows would not say in time.
    pub name: String,
}

fn every_handle() -> Result<Vec<u64>, String> {
    let mut length = 1usize << 20;
    for _ in 0..12 {
        // u64 keeps the entries aligned.
        let mut buffer = vec![0u64; length / 8];
        let mut needed = 0u32;
        // SAFETY: the buffer is as long as the size given.
        let status = unsafe {
            NtQuerySystemInformation(
                HANDLES,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
                &mut needed,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            length = (needed as usize).max(length) + (1 << 18);
            continue;
        }
        if status.is_err() {
            return Err("Windows will not list handles.".to_owned());
        }
        return Ok(buffer);
    }
    Err("The list of handles kept growing.".to_owned())
}

fn entries_of(pid: u32) -> Result<Vec<Entry>, String> {
    let buffer = every_handle()?;
    // Two words, the count and a reserved one, then the entries.
    let count = buffer[0] as usize;
    let room = (buffer.len() - 2) * 8 / size_of::<Entry>();
    // SAFETY: Windows wrote `count` entries after the two words, and no more
    // than fit are taken.
    let all = unsafe {
        std::slice::from_raw_parts(buffer.as_ptr().add(2).cast::<Entry>(), count.min(room))
    };
    Ok(all
        .iter()
        .filter(|e| e.process == pid as usize)
        .copied()
        .collect())
}

/// Text that `NtQueryObject` answers with.
fn query(handle: HANDLE, class: OBJECT_INFORMATION_CLASS) -> Option<String> {
    let mut buffer = vec![0u64; 1024];
    let mut needed = 0;
    // SAFETY: the buffer is as long as the size given.
    let status = unsafe {
        NtQueryObject(
            Some(handle),
            class,
            Some(buffer.as_mut_ptr().cast()),
            (buffer.len() * 8) as u32,
            Some(&mut needed),
        )
    };
    if status.is_err() {
        return None;
    }
    // Both answers begin with a UNICODE_STRING that points into the buffer.
    // SAFETY: Windows wrote it.
    let text = unsafe { &*buffer.as_ptr().cast::<UNICODE_STRING>() };
    if text.Buffer.is_null() {
        return Some(String::new());
    }
    // SAFETY: the length is in bytes and lies inside the buffer.
    let wide = unsafe { std::slice::from_raw_parts(text.Buffer.0, text.Length as usize / 2) };
    Some(String::from_utf16_lossy(wide))
}

/// `\REGISTRY\MACHINE\x` as people write it.
fn friendly(name: String) -> String {
    if let Some(rest) = name.strip_prefix(r"\REGISTRY\MACHINE") {
        format!("HKLM{rest}")
    } else if let Some(rest) = name.strip_prefix(r"\REGISTRY\USER") {
        format!("HKU{rest}")
    } else {
        name
    }
}

fn file_name(handle: HANDLE) -> String {
    // SAFETY: the handle is ours and open.
    let kind = unsafe { GetFileType(handle) };
    if kind == FILE_TYPE_PIPE {
        return "(pipe or socket)".to_owned();
    }
    if kind == FILE_TYPE_CHAR {
        return "(console or device)".to_owned();
    }
    if kind != FILE_TYPE_DISK {
        return String::new();
    }
    let mut path = [0u16; 2048];
    // SAFETY: the buffer's length is passed with it.
    let length =
        unsafe { GetFinalPathNameByHandleW(handle, &mut path, FILE_NAME_NORMALIZED) } as usize;
    if length == 0 || length >= path.len() {
        return String::new();
    }
    let path = String::from_utf16_lossy(&path[..length]);
    path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
}

fn describe(copy: HANDLE) -> (String, String) {
    let kind = query(copy, TYPE).unwrap_or_default();
    let name = match kind.as_str() {
        "File" => file_name(copy),
        // SAFETY: the handle is ours; a missing right only gives 0.
        "Process" => match unsafe { GetProcessId(copy) } {
            0 => String::new(),
            id => format!("PID {id}"),
        },
        // SAFETY: as above.
        "Thread" => match unsafe { GetThreadId(copy) } {
            0 => String::new(),
            id => format!("thread {id}"),
        },
        "EtwRegistration"
        | "IoCompletion"
        | "TpWorkerFactory"
        | "IRTimer"
        | "WaitCompletionPacket" => String::new(),
        _ => query(copy, NAME).map(friendly).unwrap_or_default(),
    };
    (kind, name)
}

/// Ask about handles on a thread of their own, so that one which never answers
/// costs a moment and not the whole list.
struct Asker {
    ask: mpsc::Sender<usize>,
    answer: mpsc::Receiver<(String, String)>,
}

impl Asker {
    fn new() -> Self {
        let (ask, asked) = mpsc::channel::<usize>();
        let (tell, answer) = mpsc::channel();
        std::thread::spawn(move || {
            for copy in asked {
                let copy = HANDLE(copy as *mut std::ffi::c_void);
                let found = describe(copy);
                // SAFETY: this thread owns the copy and closes it once.
                let _ = unsafe { CloseHandle(copy) };
                if tell.send(found).is_err() {
                    break;
                }
            }
        });
        Self { ask, answer }
    }
}

/// Every handle a process holds. Needs the right to copy its handles, which
/// Windows refuses for protected processes and, without administrator, for
/// programs of other users.
pub fn of(pid: u32) -> Result<Vec<Held>, String> {
    // SAFETY: asks only for the right to copy handles.
    let process = unsafe { OpenProcess(PROCESS_DUP_HANDLE, false, pid) }
        .map_err(|_| "Windows will not show what this program holds open.".to_owned())?;
    let entries = entries_of(pid);
    let mut asker = Asker::new();
    let started = Instant::now();
    let mut found = Vec::new();
    for entry in entries.as_ref().map(Vec::as_slice).unwrap_or_default() {
        if started.elapsed() > BUDGET {
            break;
        }
        let mut copy = HANDLE::default();
        // SAFETY: the source process is open; a handle that closed meanwhile
        // only fails.
        let copied = unsafe {
            DuplicateHandle(
                process,
                HANDLE(entry.handle as *mut std::ffi::c_void),
                GetCurrentProcess(),
                &mut copy,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if copied.is_err() {
            continue;
        }
        if asker.ask.send(copy.0 as usize).is_err() {
            break;
        }
        let (kind, name) = match asker.answer.recv_timeout(PATIENCE) {
            Ok(found) => found,
            Err(_) => {
                // That thread is stuck on this handle; leave it behind.
                asker = Asker::new();
                ("File".to_owned(), "(did not answer)".to_owned())
            }
        };
        found.push(Held {
            value: entry.handle,
            kind,
            name,
        });
    }
    // SAFETY: opened above, closed once.
    let _ = unsafe { CloseHandle(process) };
    entries?;
    // Named ones first, files at the top.
    found.sort_by(|a, b| {
        (a.name.is_empty(), a.kind != "File", &a.kind, &a.name).cmp(&(
            b.name.is_empty(),
            b.kind != "File",
            &b.kind,
            &b.name,
        ))
    });
    Ok(found)
}

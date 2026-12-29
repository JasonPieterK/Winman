//! Scheduled tasks that run at sign in or when Windows starts.

use std::io::Write;

use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::TaskScheduler::{
    IExecAction, IRegisteredTask, ITaskFolder, ITaskService, TASK_ENUM_HIDDEN, TASK_TRIGGER_BOOT,
    TASK_TRIGGER_LOGON, TASK_TRIGGER_TYPE2, TaskScheduler,
};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::core::{BSTR, Interface, Result};

use crate::startup::{Item, Place};

/// Tasks under this folder are Windows' own. Conn shows and never changes them.
const WINDOWS: &str = r"\microsoft\windows\";

/// `BSTR` is a counted wide string.
fn text(value: &BSTR) -> String {
    String::from_utf16_lossy(value)
}

fn connect() -> Result<ITaskService> {
    // SAFETY: COM is started once per thread; a second call only says so.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let empty = VARIANT::default();
        service.Connect(&empty, &empty, &empty, &empty)?;
        Ok(service)
    }
}

/// A collection index. The collections start at 1.
fn index(i: i32) -> VARIANT {
    let mut value = VARIANT::default();
    // SAFETY: the variant is zeroed, and a 32-bit number owns nothing.
    unsafe {
        let inner = &mut *value.Anonymous.Anonymous;
        inner.vt = VT_I4;
        inner.Anonymous.lVal = i;
    }
    value
}

/// Whether the task runs at sign in or boot, and the program it runs.
fn starts(task: &IRegisteredTask) -> Result<Option<String>> {
    // SAFETY: the task and everything taken from it is alive; every output is
    // a valid local.
    unsafe {
        let definition = task.Definition()?;
        let triggers = definition.Triggers()?;
        let mut count = 0;
        triggers.Count(&mut count)?;
        let mut at_start = false;
        for i in 1..=count {
            let mut kind = TASK_TRIGGER_TYPE2::default();
            triggers.get_Item(i)?.Type(&mut kind)?;
            at_start |= kind == TASK_TRIGGER_LOGON || kind == TASK_TRIGGER_BOOT;
        }
        if !at_start {
            return Ok(None);
        }
        let actions = definition.Actions()?;
        let mut count = 0;
        actions.Count(&mut count)?;
        let mut command = BSTR::new();
        if count > 0
            && let Ok(run) = actions.get_Item(1)?.cast::<IExecAction>()
        {
            run.Path(&mut command)?;
        }
        Ok(Some(text(&command)))
    }
}

fn walk(folder: &ITaskFolder, depth: u32, found: &mut Vec<Item>) {
    // SAFETY: the folder is alive and each index is within the count.
    unsafe {
        if let Ok(tasks) = folder.GetTasks(TASK_ENUM_HIDDEN.0) {
            for i in 1..=tasks.Count().unwrap_or(0) {
                let Ok(task) = tasks.get_Item(&index(i)) else {
                    continue;
                };
                let (Ok(path), Ok(title), Ok(Some(command))) =
                    (task.Path(), task.Name(), starts(&task))
                else {
                    continue;
                };
                let path = text(&path);
                found.push(Item {
                    locked: path.to_ascii_lowercase().starts_with(WINDOWS),
                    enabled: task.Enabled().is_ok_and(|on| on.0 != 0),
                    title: text(&title),
                    name: path,
                    command,
                    place: Place::Task,
                    broken: false,
                });
            }
        }
        if depth < 8
            && let Ok(folders) = folder.GetFolders(0)
        {
            for i in 1..=folders.Count().unwrap_or(0) {
                if let Ok(next) = folders.get_Item(&index(i)) {
                    walk(&next, depth + 1, found);
                }
            }
        }
    }
}

/// Every task that starts with Windows. Empty if the scheduler cannot be read.
pub fn list() -> Vec<Item> {
    let mut found = Vec::new();
    if let Ok(service) = connect() {
        // SAFETY: the service is connected.
        if let Ok(root) = unsafe { service.GetFolder(&BSTR::from(r"\")) } {
            walk(&root, 0, &mut found);
        }
    }
    found
}

fn find(path: &str) -> Result<(ITaskFolder, BSTR, IRegisteredTask)> {
    let (folder, name) = path.rsplit_once('\\').unwrap_or(("", path));
    let folder = if folder.is_empty() { r"\" } else { folder };
    let service = connect()?;
    // SAFETY: the service is connected and both names are valid strings.
    unsafe {
        let folder = service.GetFolder(&BSTR::from(folder))?;
        let name = BSTR::from(name);
        let task = folder.GetTask(&name)?;
        Ok((folder, name, task))
    }
}

fn refuse(path: &str) -> std::result::Result<(), String> {
    if path.to_ascii_lowercase().starts_with(WINDOWS) {
        Err("Conn does not change Windows' own tasks.".to_owned())
    } else {
        Ok(())
    }
}

pub fn set_enabled(path: &str, on: bool) -> std::result::Result<(), String> {
    refuse(path)?;
    let (_, _, task) = find(path).map_err(|e| e.message())?;
    // SAFETY: the task is alive.
    unsafe { task.SetEnabled(VARIANT_BOOL(if on { -1 } else { 0 })) }.map_err(|e| e.message())
}

/// Delete a task, after saving what it was.
pub fn delete(path: &str) -> std::result::Result<(), String> {
    refuse(path)?;
    let (folder, name, task) = find(path).map_err(|e| e.message())?;
    // SAFETY: the task is alive.
    let xml = text(&unsafe { task.Xml() }.map_err(|e| e.message())?);
    let saved = crate::journal::data_dir().join("removed");
    std::fs::create_dir_all(&saved).map_err(|e| e.to_string())?;
    let file = format!("task{}.xml", path.replace(['\\', ':'], "-"));
    std::fs::File::create(saved.join(file))
        .and_then(|mut f| f.write_all(xml.as_bytes()))
        .map_err(|e| e.to_string())?;
    // SAFETY: the folder is alive and the name is its task.
    unsafe { folder.DeleteTask(&name, 0) }.map_err(|e| e.message())
}

//! The real guard program puts things back when Conn goes away.
#![cfg(windows)]

use std::collections::BTreeMap;
use std::os::windows::io::AsHandle;
use std::process::{Command, Stdio};
use std::time::Duration;

use conn_core::journal::Journal;
use conn_core::win::engine::Engine;
use conn_core::{App, Kind, Limits, Proc};
use conn_power::apps;

#[test]
fn closing_conn_releases_everything() {
    let mut child = Command::new("ping")
        .args(["-n", "60", "127.0.0.1"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let handle = apps::open(pid).unwrap();
    let before = apps::class(handle.as_handle());

    let app = App {
        key: "conn-guard-test.exe".into(),
        name: "Test".into(),
        exe: None,
        kind: Kind::App,
        procs: vec![Proc {
            pid,
            ..Proc::default()
        }],
        cpu: 0.0,
        ram: 0,
        disk: 0,
        gpu: None,
    };
    let path = std::env::temp_dir().join(format!("conn-guard-{pid}.txt"));
    let mut engine = Engine::new(path.clone());
    let limits = Limits {
        cpu: 10,
        priority: 0,
        ..Limits::default()
    };
    engine.sync(
        std::slice::from_ref(&app),
        &BTreeMap::from([(app.key.clone(), limits)]),
        &[],
    );
    assert_eq!(apps::class(handle.as_handle()), Some(0));

    let mut guard = Command::new(env!("CARGO_BIN_EXE_conn"))
        .arg("--guard")
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(1));
    // Closing the pipe is what Conn dying looks like.
    drop(guard.stdin.take());
    guard.wait().unwrap();

    assert_eq!(apps::class(handle.as_handle()), before);
    assert!(Journal::load(&path).unwrap().is_empty());
    child.kill().unwrap();
    let _ = child.wait();
    let _ = std::fs::remove_file(path);
}

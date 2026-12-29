//! The engine on a real Windows program: apply, read back, put back.
#![cfg(windows)]

use std::collections::BTreeMap;
use std::os::windows::io::AsHandle;
use std::process::{Command, Stdio};

use conn_core::journal::Journal;
use conn_core::win::engine::Engine;
use conn_core::{App, Kind, Limits, Proc};
use conn_power::apps;

#[test]
fn limits_go_on_and_come_off() {
    let mut child = Command::new("ping")
        .args(["-n", "60", "127.0.0.1"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let handle = apps::open(pid).unwrap();
    let before = (
        apps::class(handle.as_handle()),
        apps::affinity(handle.as_handle()).map(|a| a.0),
        apps::io_priority(handle.as_handle()),
    );

    // Named as an ordinary app, so the engine will touch it.
    let app = App {
        key: "conn-test.exe".into(),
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
    let path = std::env::temp_dir().join(format!("conn-engine-{pid}.txt"));
    let mut engine = Engine::new(path.clone());
    let limits = Limits {
        cpu: 20,
        cores: 1,
        priority: 0,
        efficiency: true,
        ram_low: true,
        gpu: 0,
        disk_low: true,
        ram_total: Some(512 * 1024 * 1024),
        upload: Some(1_000_000),
        ..Limits::default()
    };
    let wanted = BTreeMap::from([(app.key.clone(), limits)]);

    // Twice: once from neutral, then again after ALL OFF.
    for round in 0..2 {
        let failed = engine.sync(std::slice::from_ref(&app), &wanted, &[]);
        println!("round {round}, refused: {failed:?}");
        assert_eq!(apps::class(handle.as_handle()), Some(0));
        assert_eq!(apps::affinity(handle.as_handle()).map(|a| a.0), Some(1));
        assert!(apps::efficiency(handle.as_handle()));
        assert_eq!(apps::io_priority(handle.as_handle()), Some(apps::IO_LOW));
        // Windows refuses this for a program that never touched the GPU on
        // some machines, so only a change it accepted is checked.
        if !failed.iter().any(|f| f.contains("GPU priority")) {
            assert_eq!(apps::gpu_class(handle.as_handle()), Some(0));
        }
        assert!(!Journal::load(&path).unwrap().is_empty());

        engine.release_all();
        assert_eq!(apps::class(handle.as_handle()), before.0);
        assert_eq!(apps::affinity(handle.as_handle()).map(|a| a.0), before.1);
        assert_eq!(apps::io_priority(handle.as_handle()), before.2);
        assert!(!apps::efficiency(handle.as_handle()));
        assert!(Journal::load(&path).unwrap().is_empty());
    }

    child.kill().unwrap();
    let _ = child.wait();
    let _ = std::fs::remove_file(path);
}

//! The Services, Startup and Network readers on a real Windows.
#![cfg(windows)]

use std::net::{TcpListener, TcpStream};

use conn_core::Sampler;
use conn_core::journal::Journal;
use conn_core::services::{Action, State};
use conn_core::startup::Place;
use conn_core::win::{engine, machine, net, services, startup, tools};

#[test]
fn services_are_listed_and_locks_hold() {
    let list = services::list().unwrap();
    assert!(list.len() > 50);
    let rpc = list.iter().find(|s| s.name.eq_ignore_ascii_case("rpcss"));
    let rpc = rpc.expect("RpcSs exists");
    assert!(rpc.locked);
    assert_eq!(rpc.state, State::Running);
    assert!(services::act("RpcSs", Action::Stop).is_err());
}

#[test]
fn startup_entry_switches_off_and_on() {
    let folder = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap())
        .join(r"Microsoft\Windows\Start Menu\Programs\Startup");
    std::fs::create_dir_all(&folder).unwrap();
    let name = format!("conn-test-{}.txt", std::process::id());
    std::fs::write(folder.join(&name), "test").unwrap();
    let find = || {
        startup::list()
            .into_iter()
            .find(|i| i.name == name)
            .unwrap()
    };

    assert!(find().enabled);
    startup::set_enabled(Place::UserFolder, &name, false).unwrap();
    assert!(!find().enabled);
    startup::set_enabled(Place::UserFolder, &name, true).unwrap();
    assert!(find().enabled);
    std::fs::remove_file(folder.join(&name)).unwrap();
}

#[test]
fn own_connections_show_with_the_right_ports() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let _client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _server = listener.accept().unwrap();
    let mine: Vec<_> = net::list()
        .into_iter()
        .filter(|c| c.pid == std::process::id() && c.tcp)
        .collect();
    assert!(
        mine.iter()
            .any(|c| c.local.port() == port && c.remote.is_none())
    );
    assert!(
        mine.iter()
            .any(|c| c.remote.is_some_and(|r| r.port() == port) && c.can_close())
    );
}

/// Run a Windows tool that sets something up for a test.
fn run(program: &str, arguments: &[&str]) {
    let status = std::process::Command::new(program)
        .args(arguments)
        .status()
        .unwrap();
    assert!(status.success(), "{program} {arguments:?}");
}

#[test]
fn a_service_of_another_company_is_deleted_and_noted() {
    let name = format!("ConnTest{}", std::process::id());
    let exe = r#""C:\ConnTest\nothing.exe""#;
    run(
        "sc.exe",
        &["create", &name, "binPath=", exe, "start=", "demand"],
    );
    let found = services::list()
        .unwrap()
        .into_iter()
        .find(|s| s.name == name);
    assert!(found.expect("listed").path.contains("nothing.exe"));
    services::act(&name, Action::Delete).unwrap();
    assert!(services::list().unwrap().iter().all(|s| s.name != name));
    let note = conn_core::journal::data_dir().join(r"removed\services.txt");
    assert!(std::fs::read_to_string(note).unwrap().contains(&name));
    // Windows' own are refused even though they are not on the locked list.
    let error = services::act("Spooler", Action::Delete).unwrap_err();
    assert!(error.contains("Windows"), "{error}");
}

#[test]
fn a_scheduled_task_switches_off_and_is_deleted() {
    let name = format!("ConnTest{}", std::process::id());
    let path = format!(r"\{name}");
    let command = r"C:\Windows\System32\cmd.exe";
    run(
        "schtasks.exe",
        &[
            "/Create", "/TN", &name, "/SC", "ONLOGON", "/TR", command, "/F",
        ],
    );
    let find = || startup::list().into_iter().find(|i| i.name == path);
    let item = find().expect("listed");
    assert_eq!(item.place, Place::Task);
    assert!(item.enabled && !item.locked && !item.broken);
    startup::set_enabled(Place::Task, &path, false).unwrap();
    assert!(!find().unwrap().enabled);
    startup::delete(Place::Task, &path).unwrap();
    assert!(find().is_none());
    assert!(startup::delete(Place::Task, r"\Microsoft\Windows\Defrag\ScheduledDefrag").is_err());
}

#[test]
fn a_run_entry_is_deleted_and_a_copy_kept() {
    let name = format!("ConnTest{}", std::process::id());
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    run(
        "reg.exe",
        &["add", key, "/v", &name, "/d", r"C:\ConnTest\gone.exe", "/f"],
    );
    let find = || startup::list().into_iter().find(|i| i.name == name);
    assert!(find().expect("listed").broken);
    startup::delete(Place::UserRun, &name).unwrap();
    assert!(find().is_none());
    let note = conn_core::journal::data_dir().join(r"removed\startup.txt");
    assert!(std::fs::read_to_string(note).unwrap().contains("gone.exe"));
}

#[test]
fn power_plans_are_listed() {
    let plans = conn_core::win::power::list();
    let active = conn_core::win::power::active().unwrap();
    assert!(plans.iter().any(|p| p.id == active && !p.name.is_empty()));
    conn_core::win::power::set(active).unwrap();
}

#[test]
fn sensors_read_without_failing() {
    let mut sampler = conn_core::Sampler::new();
    sampler.sample();
    // A build machine has no sensors; the call must still answer.
    let machine = sampler.machine();
    for disk in &machine.disks {
        assert!(disk.temperature.is_none_or(|c| c > 0 && c < 150));
    }
}

#[test]
fn a_typed_command_splits_into_program_and_arguments() {
    let split = |line| tools::split(line);
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    assert_eq!(split("notepad"), pair("notepad", ""));
    assert_eq!(split(r#""C:\a b\c.exe" -x"#), pair(r"C:\a b\c.exe", "-x"));
    assert_eq!(split(r"C:\a b\c.exe /y z"), pair(r"C:\a b\c.exe", "/y z"));
    assert_eq!(split("cmd /c echo"), pair("cmd", "/c echo"));
}

#[test]
fn a_child_process_can_be_read_dumped_suspended_and_put_back() {
    // `pause` waits for a key that never comes.
    let mut child = std::process::Command::new("cmd.exe")
        .args(["/c", "pause"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    std::thread::sleep(std::time::Duration::from_millis(500));

    let mut sampler = Sampler::new();
    let (_, apps) = sampler.sample();
    let info = sampler.details(&apps).remove(&pid).expect("listed");
    assert_eq!(info.parent, std::process::id());
    assert!(info.threads > 0 && info.handles > 0 && info.private > 0);
    assert!(!info.user.is_empty());
    assert!(
        info.path.to_lowercase().ends_with("cmd.exe"),
        "{}",
        info.path
    );
    assert!(info.command.contains("pause"), "{}", info.command);
    assert!(!info.company.is_empty());
    // A build runner may start programs below normal.
    let before = info.priority;
    assert!(!before.is_empty());

    let modules = tools::modules(pid).unwrap();
    assert!(
        modules
            .iter()
            .any(|m| m.to_lowercase().ends_with("ntdll.dll"))
    );

    let folder = std::env::temp_dir().join(format!("conn-dump-{pid}"));
    let dump = tools::dump(pid, "cmd", &folder).unwrap();
    assert!(std::fs::metadata(&dump).unwrap().len() > 100_000);
    std::fs::remove_dir_all(&folder).unwrap();

    let journal = std::env::temp_dir().join(format!("conn-journal-{pid}.txt"));
    let mut engine = engine::Engine::new(journal.clone());
    // A level out of range must not reach Realtime.
    engine.set_process_priority(pid, 99).unwrap();
    assert_eq!(sampler.details(&apps)[&pid].priority, "High");
    engine.set_process_priority(pid, 0).unwrap();
    engine.set_suspended(pid, true).unwrap();
    assert_eq!(engine.suspended(), [pid]);
    let written = Journal::load(&journal).unwrap();
    assert!(written.programs.iter().any(|p| p.pid == pid && p.paused));
    assert_eq!(sampler.details(&apps)[&pid].priority, "Low");
    assert!(engine.release_all().is_empty());
    assert!(engine.suspended().is_empty());
    assert_eq!(sampler.details(&apps)[&pid].priority, before);

    child.kill().unwrap();
    child.wait().unwrap();
    std::fs::remove_file(journal).unwrap();
}

#[test]
fn a_held_file_names_its_holder() {
    let path = std::env::temp_dir().join(format!("conn-lock-{}.txt", std::process::id()));
    let _held = std::fs::File::create(&path).unwrap();
    let found = tools::locks(&path).unwrap();
    assert!(
        found.iter().any(|(pid, _)| *pid == std::process::id()),
        "{found:?}"
    );
}

#[test]
fn memory_and_disk_readings_make_sense() {
    let memory = machine::memory().unwrap();
    assert!(memory.commit_used > 0 && memory.commit_used <= memory.commit_limit);
    assert!(memory.threads > 100 && memory.handles > 1000);
    let mut kernel = machine::Kernel::default();
    assert!(kernel.read().is_none());
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(kernel.read().is_some_and(|k| (0.0..=100.0).contains(&k)));
    let mut activity = machine::Activity::open().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert!(activity.read().contains_key(&'C'));
    // Only checked for not failing: virtual drives report neither.
    machine::efficiency_cores();
    machine::drive_health(r"C:\");
}

//! The Services, Startup and Network readers on a real Windows.
#![cfg(windows)]

use std::net::{TcpListener, TcpStream};

use conn_core::journal::Journal;
use conn_core::services::{Action, State};
use conn_core::startup::Place;
use conn_core::win::{engine, machine, net, services, startup, tools};
use conn_core::{App, Kind, Limits, Sampler};

/// Tests that load the processor or wait on it take turns.
static HEAVY: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
    HEAVY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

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
    assert_eq!(engine.release_all(), Vec::<String>::new());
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

/// A process that writes into this many megabytes and then waits.
fn memory_user(megabytes: u32) -> std::process::Child {
    let script = format!(
        "$a = New-Object byte[] ({megabytes}MB); \
         for ($i = 0; $i -lt $a.Length; $i += 4096) {{ $a[$i] = 1 }}; \
         Start-Sleep -Seconds 120"
    );
    std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &script])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

/// The sample's entry for these processes, as one app.
fn app_of(sampler: &mut Sampler, pids: &[u32]) -> App {
    let (_, apps) = sampler.sample();
    let procs: Vec<_> = apps
        .iter()
        .flat_map(|a| a.procs.iter())
        .filter(|p| pids.contains(&p.pid))
        .cloned()
        .collect();
    assert_eq!(procs.len(), pids.len());
    App {
        key: "conn-test-memory".to_owned(),
        name: "Test".to_owned(),
        exe: None,
        kind: Kind::App,
        cpu: procs.iter().map(|p| p.cpu).sum(),
        ram: procs.iter().map(|p| p.ram).sum(),
        disk: 0,
        gpu: None,
        procs,
    }
}

#[test]
fn a_ram_cap_is_on_the_whole_app_and_lowers_what_it_shows() {
    const MB: u64 = 1024 * 1024;
    let _turn = turn();
    let mut children = [memory_user(300), memory_user(300)];
    let pids: Vec<u32> = children.iter().map(std::process::Child::id).collect();
    let mut sampler = Sampler::new();
    let mut before = app_of(&mut sampler, &pids);
    for _ in 0..240 {
        if before.ram > 600 * MB {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        before = app_of(&mut sampler, &pids);
    }
    assert!(before.ram > 600 * MB, "{}", before.ram / MB);

    let journal = std::env::temp_dir().join(format!("conn-ram-{}.txt", std::process::id()));
    let mut engine = engine::Engine::new(journal.clone());
    let limits = Limits {
        ram_loaded: Some(256 * MB),
        ..Limits::default()
    };
    let wanted = std::collections::BTreeMap::from([(before.key.clone(), limits)]);
    let failed = engine.sync(std::slice::from_ref(&before), &wanted, &[]);
    assert!(failed.is_empty(), "{failed:?}");
    std::thread::sleep(std::time::Duration::from_secs(2));
    let after = app_of(&mut sampler, &pids);
    assert!(after.ram < 320 * MB, "{}", after.ram / MB);
    assert_eq!(engine.release_all(), Vec::<String>::new());

    for child in &mut children {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    let _ = std::fs::remove_file(journal);
}

#[test]
fn a_cpu_limit_falls_back_to_cores_where_a_percentage_cannot_reach() {
    let _turn = turn();
    use std::os::windows::io::AsHandle;

    let cores = std::thread::available_parallelism().unwrap().get();
    let sleeper = || {
        std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-Command", "Start-Sleep -Seconds 120"])
            .spawn()
            .unwrap()
    };
    let (mut child, mut other) = (sleeper(), sleeper());
    let pid = child.id();
    let handle = conn_power::apps::open(pid).unwrap();
    let mut sampler = Sampler::new();
    let mut app = app_of(&mut sampler, &[pid]);
    // A name of its own, so that no other test shares the job.
    app.key = "walled.exe".to_owned();

    // Windows will not move a program that is already in a job into another
    // one that has members, which is how some programs wall themselves off.
    let wall = conn_power::job::Job::create(None).unwrap();
    wall.assign(handle.as_handle()).unwrap();
    let name = format!("Local\\Conn-{}-{}", std::process::id(), app.key);
    let taken = conn_power::job::Job::create(Some(&name)).unwrap();
    let decoy = conn_power::apps::open(other.id()).unwrap();
    taken.assign(decoy.as_handle()).unwrap();

    let journal = std::env::temp_dir().join(format!("conn-cpu-{}.txt", std::process::id()));
    let mut engine = engine::Engine::new(journal.clone());
    let limits = Limits {
        cpu: 50,
        ..Limits::default()
    };
    let wanted = std::collections::BTreeMap::from([(app.key.clone(), limits)]);
    engine.sync(std::slice::from_ref(&app), &wanted, &[]);
    let (mask, _) =
        conn_power::apps::affinity(std::os::windows::io::AsHandle::as_handle(&handle)).unwrap();
    assert_eq!(mask.count_ones() as usize, (cores * 50 + 50) / 100);
    assert!(engine.notes()[&app.key][0].contains("cores"));

    assert_eq!(engine.release_all(), Vec::<String>::new());
    let (mask, _) =
        conn_power::apps::affinity(std::os::windows::io::AsHandle::as_handle(&handle)).unwrap();
    assert_eq!(mask.count_ones() as usize, cores);
    for process in [&mut child, &mut other] {
        process.kill().unwrap();
        process.wait().unwrap();
    }
    let _ = std::fs::remove_file(journal);
}

/// A real browser: several processes, some walled into jobs of their own, all
/// busy. The limits have to hold the lot of them.
#[test]
fn limits_hold_a_whole_browser() {
    let _turn = turn();
    let Some(browser) = [
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    ]
    .into_iter()
    .map(std::path::Path::new)
    .find(|p| p.exists()) else {
        println!("no browser on this PC, nothing to check");
        return;
    };
    let key = browser
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_lowercase();
    let folder = std::env::temp_dir().join(format!("conn-browser-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let page = folder.join("busy.html");
    std::fs::write(
        &page,
        "<script>const work = URL.createObjectURL(new Blob(['for(;;){}']));\
         for (let i = 0; i < 8; i++) new Worker(work);</script>",
    )
    .unwrap();
    let mut child = std::process::Command::new(browser)
        .args([
            "--headless=new",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--remote-debugging-port=0",
        ])
        .arg(format!(
            "--user-data-dir={}",
            folder.join("profile").display()
        ))
        .arg(format!(
            "file:///{}",
            page.display().to_string().replace('\\', "/")
        ))
        .spawn()
        .unwrap();

    let mut sampler = Sampler::new();
    let find = |sampler: &mut Sampler| {
        sampler
            .sample()
            .1
            .into_iter()
            .find(|a| a.key == key)
            .expect("the browser is listed")
    };
    let rest = || std::thread::sleep(std::time::Duration::from_secs(1));
    let began = std::time::Instant::now();
    // Wait until the page's workers are really burning the processor.
    let mut before = None;
    for _ in 0..40 {
        rest();
        let app = find(&mut sampler);
        let busy = app.cpu > 45.0;
        before = Some(app);
        if busy {
            break;
        }
    }
    let before = before.unwrap();
    let warmed = began.elapsed().as_secs();

    let journal = folder.join("journal.txt");
    let mut engine = engine::Engine::new(journal);
    let cap = 200 * 1024 * 1024;
    let limits = Limits {
        cpu: 25,
        ram_loaded: Some(cap),
        ..Limits::default()
    };
    let wanted = std::collections::BTreeMap::from([(key.clone(), limits)]);
    let mut refused = Vec::new();
    for _ in 0..14 {
        let app = find(&mut sampler);
        refused.extend(engine.sync(std::slice::from_ref(&app), &wanted, &[]));
        rest();
    }
    let after = find(&mut sampler);
    let story = format!(
        "warm up {warmed} s, all {} s; before {:.0}% CPU, {} MB, {} processes; after {:.0}% CPU, {} MB, {} processes; notes {:?}; refused {:?}",
        began.elapsed().as_secs(),
        before.cpu,
        before.ram >> 20,
        before.procs.len(),
        after.cpu,
        after.ram >> 20,
        after.procs.len(),
        engine.notes().get(&key),
        refused.first(),
    );
    println!("{story}");
    let failed = engine.release_all();
    // For any that would not go back: is it still there, and what is it?
    let stuck: Vec<String> = failed
        .iter()
        .filter_map(|words| {
            let pid: u32 = words.strip_prefix("program ")?.split(':').next()?.parse().ok()?;
            let shell = std::process::Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-Command",
                    &format!(
                        "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={pid}'; \
                         if ($p) {{ \"alive, cores $((Get-Process -Id {pid}).ProcessorAffinity): $($p.CommandLine)\" }} else {{ 'gone' }}"
                    ),
                ])
                .output()
                .ok()?;
            let answer = String::from_utf8_lossy(&shell.stdout);
            Some(format!("{words} -> {}", answer.chars().take(300).collect::<String>()))
        })
        .collect();
    let _ = std::process::Command::new("taskkill")
        .args(["/T", "/F", "/PID", &child.id().to_string()])
        .output();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&folder);

    assert!(before.procs.len() >= 3, "{story}");
    assert!(before.cpu > 45.0, "{story}");
    assert!(after.cpu < 40.0, "{story}");
    assert!(after.ram < before.ram && after.ram < cap * 3 / 2, "{story}");
    assert!(failed.is_empty(), "{stuck:#?}");
}

#[test]
fn the_handles_of_a_process_are_listed_with_their_names() {
    let path = std::env::temp_dir().join(format!("conn-held-{}.txt", std::process::id()));
    let file = std::fs::File::create(&path).unwrap();
    let held = conn_core::win::handles::of(std::process::id()).unwrap();
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        held.iter()
            .any(|h| h.kind == "File" && h.name.ends_with(&name)),
        "{held:?}"
    );
    assert!(held.iter().any(|h| h.kind == "Key"), "{held:?}");
    drop(file);
    let _ = std::fs::remove_file(path);
}

#[test]
fn process_counters_are_read_for_this_program() {
    let all = conn_core::win::counters::all();
    let own = all
        .get(&std::process::id())
        .expect("this program is listed");
    assert!(own.switches > 0, "{own:?}");
    assert!(own.commit > 1 << 20, "{own:?}");
    assert!(own.virtual_size > own.commit, "{own:?}");
    assert!(own.peak_threads >= 1, "{own:?}");
    assert!(!own.suspended);
    let mut child = std::process::Command::new("ping")
        .args(["-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let journal = std::env::temp_dir().join(format!("conn-counters-{}.txt", std::process::id()));
    let mut engine = engine::Engine::new(journal);
    let paused = engine.set_suspended(child.id(), true);
    std::thread::sleep(std::time::Duration::from_millis(200));
    let seen = conn_core::win::counters::all()
        .get(&child.id())
        .map(|c| c.suspended);
    let _ = engine.set_suspended(child.id(), false);
    let _ = child.kill();
    let _ = child.wait();
    paused.unwrap();
    assert_eq!(seen, Some(true));
}

#[test]
fn windows_own_files_count_as_signed() {
    use conn_core::win::signature::{Signed, check};
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    // Signed by catalog, not inside the file.
    for file in ["notepad.exe", "cmd.exe"] {
        assert_eq!(
            check(&system.join(file).display().to_string()).0,
            Signed::Yes,
            "{file}"
        );
    }
    // This test program is nobody's.
    let own = std::env::current_exe().unwrap().display().to_string();
    assert_eq!(check(&own).0, Signed::No);
}

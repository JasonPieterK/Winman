//! The Services, Startup and Network readers on a real Windows.
#![cfg(windows)]

use std::net::{TcpListener, TcpStream};

use conn_core::services::{Action, State};
use conn_core::startup::Place;
use conn_core::win::{net, services, startup};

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

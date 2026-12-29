//! Starting a program as SYSTEM and as TrustedInstaller, on a real Windows.
//! It needs administrator rights, which the build machine has.
#![cfg(windows)]

use std::process::Command;
use std::time::{Duration, Instant};

fn who(level: &str) -> Option<String> {
    let file = std::env::temp_dir().join(format!("conn-who-{level}-{}.txt", std::process::id()));
    // A file both accounts can write.
    let file = std::path::PathBuf::from(r"C:\Windows\Temp").join(file.file_name()?);
    let _ = std::fs::remove_file(&file);
    let line = format!("cmd.exe /c whoami /all > {}", file.display());
    let status = Command::new(env!("CARGO_BIN_EXE_conn"))
        .args(["--as", level, &line])
        .status()
        .ok()?;
    if !status.success() {
        return None;
    }
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(500));
        if let Ok(text) = std::fs::read(&file)
            && text.len() > 200
        {
            let _ = std::fs::remove_file(&file);
            return Some(String::from_utf8_lossy(&text).to_lowercase());
        }
    }
    None
}

fn elevated() -> bool {
    Command::new("net")
        .args(["session"])
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn a_program_starts_as_system_and_as_trusted_installer() {
    if !elevated() {
        return;
    }
    let system = who("system").expect("a program as SYSTEM");
    assert!(system.contains(r"nt authority\system"), "{system}");
    let trusted = who("trusted").expect("a program as TrustedInstaller");
    assert!(
        trusted.contains(r"nt service\trustedinstaller"),
        "{trusted}"
    );
}

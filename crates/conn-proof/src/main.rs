//! Proof test for Conn: which controls really work on this PC.
//!
//! One program plays every part. Run it with no arguments for the test; the
//! test starts copies of itself as the programs it limits, so it never touches
//! anything else on the PC.

#[cfg_attr(not(windows), allow(dead_code))]
mod report;
#[cfg_attr(not(windows), allow(dead_code))]
mod verdict;
#[cfg_attr(not(windows), allow(dead_code))]
mod worker;

#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod guard;
#[cfg(windows)]
mod net;
#[cfg(windows)]
mod pressure;
#[cfg(windows)]
mod render;
#[cfg(windows)]
mod suite;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    let done = |result: std::io::Result<()>| match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    };
    match args.first().map(String::as_str) {
        Some("burn") => done(worker::burn(&rest)),
        Some("canary") => done(worker::canary()),
        Some("mem") => done(worker::memory()),
        Some("upload") => done(net::worker()),
        Some("render") => done(render::worker(&rest)),
        Some("controller") => done(guard::controller(&rest)),
        Some("guard") => done(guard::run(&rest)),
        Some("restore") => suite::restore_only(),
        _ => suite::run(&args),
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("conn-proof runs on Windows 10 and 11 only.");
    std::process::exit(2);
}

//! Conn: a Windows task manager with manual controls for each app.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod assets;
mod demo;
#[cfg(windows)]
mod guard;
#[cfg(windows)]
mod install;
mod mcp;
#[cfg(windows)]
mod selftest;
#[cfg(windows)]
mod sys;
#[cfg(windows)]
mod taskmgr;
#[cfg(windows)]
mod tray;
mod ui;
mod updater;
mod worker;

use std::path::PathBuf;

/// What the command line asked for.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Made-up apps, and nothing on the PC is changed.
    pub demo: bool,
    pub light: bool,
    pub page: Option<String>,
    /// Open a dialog at start, for screenshots: `firstrun` or `giveall`.
    pub show: Option<String>,
    /// Save a picture of the window here, then close.
    pub shot: Option<PathBuf>,
    /// Start hidden beside the clock, as at sign in.
    pub hidden: bool,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--guard") {
        #[cfg(windows)]
        if let Some(journal) = args.get(1) {
            guard::run(PathBuf::from(journal));
        }
        return;
    }

    if args.first().is_some_and(|a| a == "--canary") {
        #[cfg(windows)]
        guard::canary();
        return;
    }

    if args.first().is_some_and(|a| a == "--uninstall") {
        #[cfg(windows)]
        if !as_admin(&args) {
            uninstall();
        }
        return;
    }

    #[cfg(windows)]
    if let Some(code) = service(&args) {
        std::process::exit(code);
    }

    #[cfg(windows)]
    if let Some(code) = elevated(&args) {
        std::process::exit(code);
    }

    #[cfg(windows)]
    match args.first().map(String::as_str) {
        Some("--load") => std::process::exit(i32::from(selftest::run_load(&args[1..]).is_err())),
        Some("--selftest") => std::process::exit(selftest::run(&args[1..])),
        Some("--selftest-hold") => {
            selftest::hold(
                args.get(1).map_or("", String::as_str),
                args.get(2).map_or("", String::as_str),
            );
            return;
        }
        _ => {}
    }

    if args.first().is_some_and(|a| a == "--mcp") {
        mcp::serve();
        return;
    }

    // The installer's switch for "start when I sign in".
    if args.first().is_some_and(|a| a == "--sign-in") {
        #[cfg(windows)]
        if !as_admin(&args) {
            let _ = install::set_start_at_sign_in(true);
        }
        return;
    }

    #[cfg(windows)]
    let again = args.iter().any(|a| a == "--again");
    #[cfg(windows)]
    let given = args.clone();

    let mut options = Options {
        // Only Windows has the controls, so other systems show made-up apps.
        demo: !cfg!(windows),
        ..Options::default()
    };
    let mut rest = args.into_iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--demo" => options.demo = true,
            "--light" => options.light = true,
            "--page" => options.page = rest.next(),
            "--show" => options.show = rest.next(),
            "--shot" => options.shot = rest.next().map(PathBuf::from),
            "--tray" => options.hidden = true,
            _ => {}
        }
    }
    // The real window runs with administrator rights only. Sample data and
    // pictures change nothing, so they need none.
    #[cfg(windows)]
    if !options.demo && options.shot.is_none() {
        if as_admin(&given) {
            return;
        }
        install::move_sign_in_to_task();
    }
    // A second start only brings the first window up.
    #[cfg(windows)]
    if options.shot.is_none() && !sys::only_one(options.demo, again) {
        return;
    }
    // A task manager has to keep working while another program takes all the
    // processor, so it runs a step ahead of ordinary programs.
    #[cfg(windows)]
    if !options.demo {
        sys::run_ahead();
    }
    updater::tidy();
    // Read before any thread starts, since the drawing code asks the
    // environment.
    let settings = std::fs::read_to_string(conn_core::saved::settings_file()).unwrap_or_default();
    if conn_core::saved::Settings::from_text(&settings).software_drawing {
        // SAFETY: nothing else is running yet to read the environment.
        unsafe { std::env::set_var("CONN_DRAW_SOFTWARE", "1") };
    }
    ui::run(options);
}

/// Without administrator rights, start again with them. True if this copy is
/// done, whether or not you said yes.
#[cfg(windows)]
fn as_admin(args: &[String]) -> bool {
    if conn_power::process::is_elevated() {
        return false;
    }
    // Conn's own arguments have no spaces or quotes.
    let started = std::env::current_exe().is_ok_and(|exe| sys::run_as_admin(&exe, &args.join(" ")));
    if !started {
        sys::tell("Conn needs administrator rights. It did not start.");
    }
    true
}

/// Starting a program as SYSTEM or TrustedInstaller, both sides of it.
#[cfg(windows)]
fn elevated(args: &[String]) -> Option<i32> {
    use conn_core::win::elevate::{self, Level};

    match args.first()?.as_str() {
        // Windows starts this one, as a service that lives for one launch.
        "--run-once" => {
            elevate::service(&args[1..]);
            Some(0)
        }
        // For an administrator's own command line, and the build's test.
        "--as" => {
            let level = args.get(1).and_then(|w| Level::from_word(w))?;
            let line = args.get(2..)?.join(" ");
            let outcome = std::env::current_exe()
                .map_err(|e| e.to_string())
                .and_then(|conn| elevate::run(&conn, &line, level, false));
            Some(i32::from(outcome.is_err()))
        }
        _ => None,
    }
}

/// The background service's own start and its setup. `None` for anything else.
#[cfg(windows)]
fn service(args: &[String]) -> Option<i32> {
    use conn_core::win::helper;

    let done = |result: Result<(), String>| i32::from(result.is_err());
    match args.first()?.as_str() {
        "--service" => {
            helper::run(args.get(1)?);
            Some(0)
        }
        "--service-install" => Some(done(
            helper::my_sid()
                .ok_or_else(|| "no account id".to_owned())
                .and_then(|sid| helper::install(&sid)),
        )),
        "--service-remove" => Some(done(helper::remove(
            taskmgr::is_on() || install::registered(),
        ))),
        // Used by the build's test: does the service answer this program?
        "--service-check" => Some(i32::from(
            helper::Client::connect()
                .and_then(|mut c| c.network())
                .is_none(),
        )),
        _ => None,
    }
}

#[cfg(windows)]
fn uninstall() {
    if !sys::ask("Remove Conn from this PC?") {
        return;
    }
    if !sys::only_one(false, false) {
        sys::tell("Quit Conn first, from the icon beside the clock. Then remove it again.");
        return;
    }
    let data = sys::ask("Also delete Conn's saved values, history and copies of removed entries?");
    if let Err(e) = install::uninstall(data) {
        sys::tell(&format!("Conn could not be removed: {e}"));
    }
}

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
        uninstall();
        return;
    }

    if args.first().is_some_and(|a| a == "--mcp") {
        mcp::serve();
        return;
    }

    if args.first().is_some_and(|a| a == "--remove") {
        #[cfg(windows)]
        install::remove_program();
        return;
    }

    #[cfg(windows)]
    let again = args.iter().any(|a| a == "--again");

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
    // A second start only brings the first window up.
    #[cfg(windows)]
    if options.shot.is_none() && !sys::only_one(options.demo, again) {
        return;
    }
    updater::tidy();
    ui::run(options);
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

//! Conn: a Windows task manager with manual controls for each app.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod assets;
mod demo;
#[cfg(windows)]
mod guard;
#[cfg(windows)]
mod sys;
mod ui;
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
            _ => {}
        }
    }
    ui::run(options);
}

//! Looking for a newer Conn and putting it in place. Nothing is asked of any
//! server until the release address and keys are filled in.

use conn_core::update::Release;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Installing,
    /// The new program is in place and started.
    Restart,
    Failed(String),
}

impl State {
    pub fn words(&self) -> String {
        match self {
            State::Idle => "Not checked yet.".to_owned(),
            State::Checking => "Looking for a newer version...".to_owned(),
            State::UpToDate => "You have the newest version.".to_owned(),
            State::Available(r) if r.notes.is_empty() => format!("Version {} is ready.", r.version),
            State::Available(r) => format!("Version {} is ready.\n{}", r.version, r.told()),
            State::Installing => "Downloading and checking...".to_owned(),
            State::Restart => "Starting the new version...".to_owned(),
            State::Failed(why) => why.clone(),
        }
    }
}

#[cfg(windows)]
pub fn check(beta: bool) -> State {
    use conn_core::update::{SOURCE, newer, open};
    use conn_core::win::http;

    if !SOURCE.configured() {
        return State::Idle;
    }
    // The first place that answers with a signed release wins.
    let mut found = Err("No release address.".to_owned());
    for url in SOURCE.places(beta) {
        found = http::get(&url, 64 * 1024)
            .and_then(|body| String::from_utf8(body).map_err(|_| "Not a release file.".to_owned()))
            .and_then(|text| open(&SOURCE, &text).map_err(str::to_owned));
        if found.is_ok() {
            break;
        }
    }
    match found {
        Ok(release) if newer(env!("CARGO_PKG_VERSION"), &release.version) => {
            State::Available(release)
        }
        Ok(_) => State::UpToDate,
        Err(why) => State::Failed(format!("Could not look for updates. {why}")),
    }
}

/// Download, check against the signed hash, swap the program file and start it.
#[cfg(windows)]
pub fn install(release: &Release) -> State {
    fn run(release: &Release) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // Named after the file it is part of, so two releases never mix.
        let name: String = release.sha256.chars().take(16).collect();
        let part = exe.with_extension(format!("{name}.part"));
        let mut program = Err("The release names no address.".to_owned());
        for url in &release.urls {
            program = conn_core::win::http::download(url, 200 << 20, &part).and_then(|got| {
                if release.matches(&got) {
                    Ok(got)
                } else {
                    let _ = std::fs::remove_file(&part);
                    Err("The download does not match the signed release.".to_owned())
                }
            });
            if program.is_ok() {
                break;
            }
        }
        let program = program?;
        let _ = std::fs::remove_file(&part);
        let old = exe.with_extension("old");
        let new = exe.with_extension("new");
        std::fs::write(&new, &program).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&old);
        // A running program may be renamed, though not written over.
        std::fs::rename(&exe, &old).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::rename(&new, &exe) {
            let _ = std::fs::rename(&old, &exe);
            return Err(e.to_string());
        }
        std::process::Command::new(&exe)
            .arg("--again")
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    match run(release) {
        Ok(()) => State::Restart,
        Err(why) => State::Failed(format!("The update was not installed. {why}")),
    }
}

/// The program an update replaced, removed once the new one runs.
pub fn tidy() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("old"));
    }
}

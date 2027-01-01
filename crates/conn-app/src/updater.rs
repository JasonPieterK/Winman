//! Looking for a newer Conn and putting it in place. Nothing is asked of any
//! server until the release address and keys are filled in.

use conn_core::update::Release;

use crate::ui::tr;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    /// Percent done.
    Downloading(Release, u8),
    Verifying(Release),
    /// The setup program is running and waits for this Conn to end.
    Restart,
    /// With the release when the install can be tried again.
    Failed(String, Option<Release>),
}

impl State {
    pub fn words(&self) -> String {
        let said = |words: &'static str| tr(words.into()).to_string();
        match self {
            State::Idle => said("Not checked yet."),
            State::Checking => said("Looking for a newer version..."),
            State::UpToDate => said("You have the newest version."),
            State::Available(r) => {
                let ready = format!("{} {}", said("New version"), r.version);
                if r.notes.is_empty() {
                    ready
                } else {
                    format!("{ready}\n{}", r.told())
                }
            }
            State::Downloading(_, percent) => format!("{} {percent}%", said("Downloading")),
            State::Verifying(_) => said("Checking the download"),
            State::Restart => said("Starting the new version..."),
            State::Failed(why, _) => why.clone(),
        }
    }

    /// Whether an install is under way, which a new check must not replace.
    pub fn busy(&self) -> bool {
        matches!(
            self,
            State::Downloading(..) | State::Verifying(_) | State::Restart
        )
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
        Err(why) => State::Failed(
            format!("{} {why}", tr("Could not look for updates.".into())),
            None,
        ),
    }
}

/// Download the setup program, check it against the signed hash and run it.
/// `report` hears how far it is.
#[cfg(windows)]
pub fn install(release: &Release, report: impl Fn(State)) -> State {
    use conn_core::update::fetch_checked;
    use conn_core::win::http;
    use std::os::windows::process::CommandExt as _;

    let run = || -> Result<(), String> {
        // In Program Files, so that no program without administrator rights
        // can swap the file between the check and the run. %TEMP% is not safe.
        let folder = crate::install::folder()?.join("update");
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        // Named after its hash, so two releases never mix.
        let name: String = release
            .sha256
            .chars()
            .filter(char::is_ascii_hexdigit)
            .take(16)
            .collect();
        let part = folder.join(format!("{name}.part"));
        let mut shown = 0;
        report(State::Downloading(release.clone(), 0));
        fetch_checked(
            release,
            |url| {
                http::download(url, 200 << 20, &part, |done, whole| {
                    let percent = (done * 100).checked_div(whole).unwrap_or(0).min(100) as u8;
                    if percent != shown {
                        shown = percent;
                        report(State::Downloading(release.clone(), percent));
                        if percent == 100 {
                            report(State::Verifying(release.clone()));
                        }
                    }
                })
            },
            || {
                let _ = std::fs::remove_file(&part);
            },
            std::time::Duration::from_secs(1),
        )?;
        let setup = folder.join(format!("conn-setup-{name}.exe"));
        std::fs::rename(&part, &setup).map_err(|e| e.to_string())?;
        // Detached: it outlives this Conn. /UPDATE starts the new one.
        std::process::Command::new(&setup)
            .args(["/S", "/UPDATE"])
            .creation_flags(0x0000_0008 | 0x0000_0200)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    };
    match run() {
        Ok(()) => State::Restart,
        Err(why) => State::Failed(
            format!("{} {why}", tr("The update was not installed.".into())),
            Some(release.clone()),
        ),
    }
}

/// What earlier updates left: old setup programs, and the program file the
/// setup had to move aside.
pub fn tidy() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("old"));
    }
    #[cfg(windows)]
    if let Ok(folder) = crate::install::folder() {
        for entry in std::fs::read_dir(folder.join("update"))
            .into_iter()
            .flatten()
            .flatten()
        {
            // A part file is kept, to carry on from.
            if entry.path().extension().is_some_and(|e| e == "exe") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

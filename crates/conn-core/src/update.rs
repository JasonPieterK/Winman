//! Updates: what a release says about itself, and whether to believe it.
//!
//! A release is a small text file beside the program. It is signed twice, once
//! with Ed25519 and once with ML-DSA, which a quantum computer cannot forge.
//! Both must hold before Conn downloads anything.
//!
//! The keys below are placeholders. Until they are filled in, Conn never asks
//! any server for anything.

use ed25519_dalek::{Signature as EdSignature, VerifyingKey as EdKey};
use ml_dsa::common::Key;
use ml_dsa::{KeyInit, MlDsa65, Signature, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

/// Where the newest release file is. Several addresses may be given, with
/// spaces between them: they are tried in order.
/// GitHub's address for the newest release that is not a test version.
pub const URL: &str =
    "https://github.com/JasonPieterK/conn/releases/latest/download/conn-update.txt";
/// The same for test versions.
pub const BETA_URL: &str = "REPLACE_ME_UPDATE_BETA_URL";
/// 64 hexadecimal digits, printed by `conn-release keys`.
pub const ED25519_KEY: &str = "REPLACE_ME_UPDATE_ED25519_PUBLIC_KEY";
/// 3904 hexadecimal digits, printed by `conn-release keys`.
pub const MLDSA_KEY: &str = "REPLACE_ME_UPDATE_MLDSA_PUBLIC_KEY";

/// Where releases are found and whose signature counts.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub url: &'a str,
    pub beta_url: &'a str,
    pub ed25519: &'a str,
    pub mldsa: &'a str,
}

pub const SOURCE: Source<'static> = Source {
    url: URL,
    beta_url: BETA_URL,
    ed25519: ED25519_KEY,
    mldsa: MLDSA_KEY,
};

impl Source<'_> {
    pub fn configured(&self) -> bool {
        self.url.starts_with("https://") && self.ed25519.len() == 64 && self.mldsa.len() == 3904
    }

    /// The places to ask for the release file, in order. `{arch}` in an address
    /// becomes `x64` or `arm64`, so that each kind of PC gets its own program.
    pub fn places(&self, beta: bool) -> impl Iterator<Item = String> + '_ {
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        let list = if beta && self.beta_url.starts_with("https://") {
            self.beta_url
        } else {
            self.url
        };
        list.split_whitespace()
            .filter(|url| url.starts_with("https://"))
            .map(move |url| url.replace("{arch}", arch))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// Where the setup program is: one or more places, tried in order.
    pub urls: Vec<String>,
    /// Of the setup program, in hexadecimal.
    pub sha256: String,
    /// What is new. One line in the file, where `\n` starts a new line.
    pub notes: String,
}

impl Release {
    /// The words that are signed.
    pub fn to_signed(&self) -> String {
        let urls: String = self.urls.iter().map(|u| format!("url={u}\n")).collect();
        format!(
            "version={}\n{urls}sha256={}\nnotes={}\n",
            self.version, self.sha256, self.notes
        )
    }

    /// The notes as they are read.
    pub fn told(&self) -> String {
        self.notes.replace("\\n", "\n")
    }

    /// Whether `program` is the file this release describes.
    pub fn matches(&self, program: &[u8]) -> bool {
        hex(&Sha256::digest(program)) == self.sha256.to_ascii_lowercase()
    }
}

/// The setup program a release names. `get` reads one address, carrying on
/// from what it left behind last time; `discard` drops what does not match.
pub fn fetch_checked(
    release: &Release,
    mut get: impl FnMut(&str) -> Result<Vec<u8>, String>,
    mut discard: impl FnMut(),
    pause: std::time::Duration,
) -> Result<Vec<u8>, String> {
    let mut why = "The release names no address.".to_owned();
    for url in &release.urls {
        for attempt in 1..=5 {
            match get(url) {
                Ok(got) if release.matches(&got) => return Ok(got),
                Ok(_) => {
                    discard();
                    why = "The download does not match the signed release.".to_owned();
                    // Once more from the start, then the next address.
                    if attempt == 2 {
                        break;
                    }
                }
                Err(e) => {
                    why = e;
                    std::thread::sleep(pause * attempt);
                }
            }
        }
    }
    Err(why)
}

/// The bulleted lines under `## version` in the change log.
pub fn changelog(text: &str, version: &str) -> Vec<String> {
    text.lines()
        .skip_while(|l| {
            l.strip_prefix("## ")
                .and_then(|rest| rest.split_whitespace().next())
                != Some(version)
        })
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .filter_map(|l| l.trim().strip_prefix("- ").map(str::to_owned))
        .collect()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

fn ed25519_holds(source: &Source, message: &[u8], signature: &str) -> Option<()> {
    let key: [u8; 32] = unhex(source.ed25519)?.try_into().ok()?;
    let signature: [u8; 64] = unhex(signature)?.try_into().ok()?;
    EdKey::from_bytes(&key)
        .ok()?
        .verify_strict(message, &EdSignature::from_bytes(&signature))
        .ok()
}

fn mldsa_holds(source: &Source, message: &[u8], signature: &str) -> Option<()> {
    let key = unhex(source.mldsa)?;
    let key = Key::<VerifyingKey<MlDsa65>>::try_from(key.as_slice()).ok()?;
    let signature = unhex(signature)?;
    let signature = Signature::<MlDsa65>::try_from(signature.as_slice()).ok()?;
    VerifyingKey::<MlDsa65>::new(&key)
        .verify(message, &signature)
        .ok()
}

/// Read a release file and check both signatures.
pub fn open(source: &Source, text: &str) -> Result<Release, &'static str> {
    let mut release = Release {
        version: String::new(),
        urls: Vec::new(),
        sha256: String::new(),
        notes: String::new(),
    };
    let (mut ed25519, mut mldsa) = ("", "");
    for (name, value) in text.lines().filter_map(|l| l.split_once('=')) {
        match name {
            "version" => value.clone_into(&mut release.version),
            "url" => release.urls.push(value.to_owned()),
            "sha256" => value.clone_into(&mut release.sha256),
            "notes" => value.clone_into(&mut release.notes),
            "ed25519" => ed25519 = value,
            "mldsa" => mldsa = value,
            _ => {}
        }
    }
    let message = release.to_signed();
    if ed25519_holds(source, message.as_bytes(), ed25519).is_none()
        || mldsa_holds(source, message.as_bytes(), mldsa).is_none()
    {
        return Err("The release is not signed by Conn's keys.");
    }
    if release.urls.is_empty() || !release.urls.iter().all(|u| u.starts_with("https://")) {
        return Err("The release points at an address that is not secure.");
    }
    Ok(release)
}

/// The numbers of a version, and whether it is a test version.
fn parts(version: &str) -> Option<(u32, u32, u32, bool)> {
    let (numbers, test) = match version.split_once('-') {
        Some((numbers, _)) => (numbers, true),
        None => (version, false),
    };
    let mut n = numbers.split('.').map(|p| p.parse().ok());
    let found = (n.next()??, n.next()??, n.next()??, test);
    n.next().is_none().then_some(found)
}

/// Whether `offered` is later than `current`. A finished version is later than
/// a test version with the same numbers.
pub fn newer(current: &str, offered: &str) -> bool {
    let (Some(a), Some(b)) = (parts(current), parts(offered)) else {
        return false;
    };
    (b.0, b.1, b.2, !b.3) > (a.0, a.1, a.2, !a.3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.2.0", "0.10.0"));
        assert!(newer("1.0.0-beta", "1.0.0"));
        assert!(!newer("1.0.0", "1.0.0-beta"));
        assert!(!newer("1.0.0", "1.0.0"));
        assert!(!newer("1.0.0", "junk"));
    }

    #[test]
    fn placeholders_are_not_configured() {
        assert!(!SOURCE.configured());
        assert!(open(&SOURCE, "version=9.9.9\n").is_err());
        assert_eq!(unhex("0aff"), Some(vec![10, 255]));
        assert_eq!(unhex("zz"), None);
    }

    #[test]
    fn a_download_is_retried_and_must_match() {
        let release = Release {
            version: "1.0.0".into(),
            urls: vec!["https://a".into()],
            sha256: hex(&Sha256::digest(b"good")),
            notes: String::new(),
        };
        let run = |mut answers: Vec<Result<Vec<u8>, String>>| {
            let mut dropped = 0;
            let got = fetch_checked(
                &release,
                |_| answers.remove(0),
                || dropped += 1,
                std::time::Duration::ZERO,
            );
            (got, dropped)
        };
        let broke = || Err("broke".to_owned());
        assert_eq!(
            run(vec![broke(), Ok(b"good".to_vec())]).0,
            Ok(b"good".to_vec())
        );
        let (got, dropped) = run(vec![Ok(b"bad".to_vec()), Ok(b"bad".to_vec())]);
        assert!(got.is_err());
        assert_eq!(dropped, 2);
    }

    #[test]
    fn the_change_log_has_this_version() {
        let text = "# C\n## 1.0.10\n- no\n## 1.0.1 - 2027-01-01\n- yes\ntext\n## 1.0.0\n- old\n";
        assert_eq!(changelog(text, "1.0.1"), ["yes"]);
        assert!(changelog(text, "2.0.0").is_empty());
        let own = include_str!("../../../CHANGELOG.md");
        assert!(!changelog(own, env!("CARGO_PKG_VERSION")).is_empty());
    }

    #[test]
    fn several_places_are_tried_in_order() {
        let source = Source {
            url: "https://a.example/r-{arch} https://b.example/r",
            beta_url: "REPLACE_ME",
            ed25519: "",
            mldsa: "",
        };
        let places: Vec<_> = source.places(true).collect();
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        assert_eq!(
            places,
            [
                format!("https://a.example/r-{arch}"),
                "https://b.example/r".to_owned()
            ]
        );
    }
}

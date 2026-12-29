//! Updates: what a release says about itself, and whether to believe it.
//!
//! A release is a small text file beside the program. It is signed twice, once
//! with Ed25519 and once with ML-DSA, which a quantum computer cannot forge.
//! Both must hold before Conn downloads anything.
//!
//! The addresses and keys below are placeholders. Until they are filled in,
//! Conn never asks any server for anything.

use ed25519_dalek::{Signature as EdSignature, VerifyingKey as EdKey};
use ml_dsa::common::Key;
use ml_dsa::{KeyInit, MlDsa65, Signature, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

/// Where the newest release file is.
pub const URL: &str = "REPLACE_ME_UPDATE_URL";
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub url: String,
    /// Of the program file, in hexadecimal.
    pub sha256: String,
    pub notes: String,
}

impl Release {
    /// The words that are signed.
    pub fn to_signed(&self) -> String {
        format!(
            "version={}\nurl={}\nsha256={}\nnotes={}\n",
            self.version, self.url, self.sha256, self.notes
        )
    }

    /// Whether `program` is the file this release describes.
    pub fn matches(&self, program: &[u8]) -> bool {
        hex(&Sha256::digest(program)) == self.sha256.to_ascii_lowercase()
    }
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
        url: String::new(),
        sha256: String::new(),
        notes: String::new(),
    };
    let (mut ed25519, mut mldsa) = ("", "");
    for (name, value) in text.lines().filter_map(|l| l.split_once('=')) {
        match name {
            "version" => value.clone_into(&mut release.version),
            "url" => value.clone_into(&mut release.url),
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
    if !release.url.starts_with("https://") {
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
}

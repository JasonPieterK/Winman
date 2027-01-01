//! Updates: what a release says about itself, and whether to believe it.
//!
//! A release is a small text file beside the program. It is signed twice, once
//! with Ed25519 and once with ML-DSA, which a quantum computer cannot forge.
//! Both must hold before Conn downloads anything.
//!
//! The keys below are public. The private keys stay with the publisher.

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
pub const ED25519_KEY: &str = "48f1f1563149fa6752bf2cb3c2ad213d043ea4ab6b3a421c1db6e2d985b5401e";
/// 3904 hexadecimal digits, printed by `conn-release keys`.
pub const MLDSA_KEY: &str = "381be64580e7c0b212f7079fc57432c486048fe28eb7aed2ae6e30d2ab99bb1d0990cd650b5e7e01d58da12c1935ea31fa20d099366baa0e9ca74e2a1884465680905feff672076204aaac39fae94c61518e10a4ec16d5864cf2d7096f559c2ad6ea741236162de222eeb8a632846f3e06c90e82de91ade1efeaa81f663401b666417690d1841b9d5e87d1e583ce7d5daf7483119235fa332fb7a6b7ebff0642bc5979fdd50d1118a78f31881636bf3c5ffc341d0f99b5cc4d1b435c5c71db80572b2d561930116331dead9f8e277f7cf1f98d2cadb65a29def58cfea7586b33f7c4f739a54a63f6059b5107a12749b83604a38834b0e29f1f6daedc01bae3a15679572b2b04b1dcdcd266e8ed62859aaef54bc2086bbf8e70204fabeb091482fca9ab80e7f7130cbb1abff01d120cbcb6ac2f53669ae14d597a8fbf63cb874d58a3d077f23a4ffa5360c9cc39e2123e35ee4332fc65ccfc87a4aed6d8f26660c4898b866c31ad4731f53877231469f5024b178a4eb58d436ef0ba2ba3159cc7ee4f9163bcaba5bb55a9592dee5aac4ae252e809573ce0f20af9cae5f41a4c8392e68037b5106e5b8acc6c6edfc7ee49bcce239a47ee58a08421f611242ecb6472ce41d386fba6f92ff1836574bec81f7cc900da60326c5c770e94b452dbbd7ad598f78ef0be46ee653e8b7b0aae53c34b21b14b1caca7371022bf31ef0c51d4850c91aba4f44e8546de09dc3b8ad759fe7ae7ee68bf8713c0dd4f9686f8fb64e435ccbdd292daf0643da322c7460373e6ec951b310ac94286af113a8801c7342542deaf87efbb684ce05339b08c058836d6c11f31936bf6f4f42a74f24f99a8a6b5c4655ccc770c8b786157cbf931e5c643c1a6725a1aebea7c7c0c90e50b53c56dcd999adfa8b9bea47b25f0af44991a544af8f9060071147d279c8ea8e5fbc8347ba0940f339f67bc7739c68792adf4a01ac9324d758b3b5b06c2c3d7e05c08921ee4e45d38ae4ac73341deba35a6c86fa66ec9250bf1dce7fc602781103139cf8fc57019f9639d44b722e666d519ba5610b0180b832b1e8779f4730f8d2cf60ba96a23c6151dd4a9b10829e13448a4a8d0452795a2bfec65961f01e0c8bf475c3680b9a103bfa0c9aff66e3c44c12a15b8804cb598bb574e564d8efc117940b57659f03bad20006b516e72f949694c4e7bb8a17aa67a2048f6ca689313a51bfe72d20fb8b8b617c62b8fe1864f85d20e0f9eb4d6b16c2abcfb866867189114195f2a43affea9f4fc25c7ef11d03e9c909da6826da9d42a5213ed2e75e9f0544f4433a76b2ed55d29e6e1d2345a8ffc6c7e5606c802765c9189fc4b5a64eb9e9da2bf43a9417a618d6b1b106778d8233b713d00d2e82537f6c7b1b89664adc5259f28e154b528362a5a88120c68cc4b10df7da1f1b801a60912b5bd999c6b988dc8171ae2643e53baec827a1ad7b5cb5395a84102ef85675e98cccbbf0cf42f04304a0651c4cf453ced152cb5163c76b086fe24b8f8afaedfefe46ffe37f6d5476733b37a3706478d36b4af45baed1f635ebe38c49c9b0cc62144d1275e216bcf0c37fb9e5f932dd12442cd1d960370543199897e420bfa1953015719e6d269795128e91d8997cb5a9c7667910eafade13961212eec5cb7c35252c8b2629fc4f1ded289bb2f016bccf3aea33cce7b785f1456c2be8ba87478cd4496b355a841ef9256e8d8c8ad10b60e363fde1850838c26b8e3fdcdd701e173625c317f299aa034ee01524e289625967cefb4a8adcf451de9bacac4d1c69fdc7dcfa5144520dff1e5df10e6d6dded680ff000c11845751158a6fa56c6b2e199a91aec5b8493c14e383e3babfcb629fd22e8cb0641048446ae8b4b7335a15f22cb465f6a3afc34f6155eb8fd238878a8a01470af2dc1ebef49ea2b9c2dfb7bc9b5c61679b22ce3f718bcb2ef5f6a1bb4e08a7b2f2a4953a092632449b897a85757809341759e7fd4eb9e420effb9092af9b50d8ae1239972804d3fc5fef4628194b9d2da24da5799a48855cfffd2e3b495625578b6ea771cf2351caa333e76b02a270b2d004fe44aa25f00378d994113c99669666adf686d37c8427340d0f872fa3ddef7a994893fc66509f256dc5b42362e5fc6db71f9adaf382d89438448e0d8160ecdac63f08857fc10631fffd90bd17a64284c212197fe3d9ccd9357beec3c7ce4e6dc95bdabd65b9f8ea5da4685713823419310849e3eb38fe736667dc142e2fbb11880f19d66fe0824333cb1070964be2f15eb1ff0169b0b6b45d8eb8b476398e9a409fc19c667a85f97dc3d3fab741aa92cdfb3fb5fcd9efe787144a07e41394b660d2946f0d9c5c51fc7f19078f345946b3fbb6b1c12b7773ededd71f0dd5dfb26ed47de11f269504728c0ce572cbe3644e654ada8f031e64b4d8d6235e13f2b05f114ad31a7f17e782f4b3aa27f956fcc0779c0483178ee2c45557e0dc6f2df1a7ceaf425909c2316f7950dcbe7e6d00bccbb46e5e5e5edabbb395d930156827f8241487ee3b9b5bbbdf84ab08d854fd1463d048449c4e4881416d412fbef721d76f77189becc39ca4a987eefe8e513e38eca926d26e109529b46523dbd3a8181610bfd1c762a7667ca42bbdb32dc011b182942fb818853019f92b0fd44fae56505cb6ec2af323939687d02bc1539fcb34ded02a6d1f1f7edfce6155a27b804368177bfd101892e93fa50c6e5c76da66171dbb946b504d2b752279e0163ed2925";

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
    fn the_built_in_keys_are_configured() {
        assert!(SOURCE.configured());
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

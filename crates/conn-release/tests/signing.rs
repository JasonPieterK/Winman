//! What Conn accepts, signed the way a release would be.

use conn_core::update::{Source, open};
use conn_release::Keys;

#[test]
fn a_signed_release_opens_and_a_changed_one_does_not() {
    let keys = Keys::random().unwrap();
    let (ed25519, mldsa) = keys.public();
    let source = Source {
        url: "https://example.invalid/conn.txt",
        beta_url: "https://example.invalid/beta.txt",
        ed25519: &ed25519,
        mldsa: &mldsa,
    };
    assert!(source.configured());
    let text = keys.sign(
        b"program",
        "1.2.3",
        "https://example.invalid/conn.exe https://mirror.invalid/conn.exe",
        "Fixes\nand more",
    );
    let release = open(&source, &text).unwrap();
    assert_eq!(release.version, "1.2.3");
    assert_eq!(release.told(), "Fixes\nand more");
    assert_eq!(release.urls.len(), 2);
    assert!(release.matches(b"program"));
    assert!(!release.matches(b"another program"));

    // Any change to the words, or one good signature only, is refused.
    assert!(open(&source, &text.replace("1.2.3", "9.9.9")).is_err());
    let added = text.replace("sha256=", "url=https://evil.invalid/x\nsha256=");
    assert!(open(&source, &added).is_err());
    let other = Keys::random().unwrap().sign(
        b"program",
        "1.2.3",
        "https://example.invalid/conn.exe",
        "Fixes and more",
    );
    assert!(open(&source, &other).is_err());
    let line = |text: &str, name: &str| {
        text.lines()
            .find(|l| l.starts_with(name))
            .unwrap()
            .to_owned()
    };
    for name in ["ed25519=", "mldsa="] {
        let mixed = text.replace(&line(&text, name), &line(&other, name));
        assert!(open(&source, &mixed).is_err(), "{name} alone decided");
    }
}

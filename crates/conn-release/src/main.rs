//! `conn-release keys <folder>` makes the two private keys and prints the public
//! ones. `conn-release sign <folder> <conn-setup.exe> <version> <url> <notes>` prints
//! the release file. Publishing it is a separate step that you do yourself.

use std::path::Path;
use std::process::ExitCode;

use conn_core::update::{SOURCE, hex, open, unhex};
use conn_release::Keys;

fn read_key(path: &Path) -> Result<[u8; 32], String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    unhex(text.trim())
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| format!("{} is not a key", path.display()))
}

fn keys(folder: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let keys = Keys::random()?;
    for (name, key) in [("ed25519.key", keys.ed25519), ("mldsa.key", keys.mldsa)] {
        // Never written over: losing a key means no more updates.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(folder.join(name))
            .map_err(|e| format!("{name}: {e}"))?;
        std::io::Write::write_all(&mut file, hex(&key).as_bytes()).map_err(|e| e.to_string())?;
    }
    let (ed25519, mldsa) = keys.public();
    println!("ED25519_KEY = {ed25519}\n\nMLDSA_KEY = {mldsa}");
    Ok(())
}

fn run(arguments: &[String]) -> Result<(), String> {
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words[..] {
        ["keys", folder] => keys(Path::new(folder)),
        ["sign", folder, program, version, url, notes] => {
            let keys = Keys {
                ed25519: read_key(&Path::new(folder).join("ed25519.key"))?,
                mldsa: read_key(&Path::new(folder).join("mldsa.key"))?,
            };
            let program = std::fs::read(program).map_err(|e| e.to_string())?;
            let release = keys.sign(&program, version, url, notes);
            // Keys that do not fit the program would make an update it refuses.
            if SOURCE.configured() {
                open(&SOURCE, &release)
                    .map_err(|e| format!("{e} Check the keys in conn-core/src/update.rs."))?;
            }
            print!("{release}");
            Ok(())
        }
        _ => Err(
            "usage: conn-release keys <folder>\n       conn-release sign <folder> <conn-setup.exe> <version> <url> <notes>"
                .to_owned(),
        ),
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

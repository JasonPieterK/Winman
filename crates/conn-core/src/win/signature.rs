//! Whether a program file is signed: by a signature inside it, or listed in one
//! of Windows' signed catalogs as its own files are. Nothing is fetched.
//! Checks run on a thread of their own and each file is checked once.

use std::collections::HashMap;
use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::sync::mpsc;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::Cryptography::Catalog::{
    CryptCATAdminAcquireContext2, CryptCATAdminCalcHashFromFileHandle2,
    CryptCATAdminEnumCatalogFromHash, CryptCATAdminReleaseCatalogContext,
    CryptCATAdminReleaseContext,
};
use windows::Win32::Security::WinTrust::DRIVER_ACTION_VERIFY;
use windows::core::w;

use crate::win::tools;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signed {
    Yes,
    No,
    /// Signed, but changed afterwards or by someone Windows does not trust.
    Bad,
}

/// Whether one of Windows' catalogs lists this file's contents.
fn in_catalog(path: &str) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let handle = HANDLE(file.as_raw_handle());
    let mut admin = 0isize;
    // SAFETY: a valid output and constant names.
    if unsafe {
        CryptCATAdminAcquireContext2(
            &mut admin,
            Some(&DRIVER_ACTION_VERIFY),
            w!("SHA256"),
            None,
            None,
        )
    }
    .is_err()
    {
        return false;
    }
    let mut hash = [0u8; 64];
    let mut length = hash.len() as u32;
    // SAFETY: the buffer is as long as `length` says.
    let hashed = unsafe {
        CryptCATAdminCalcHashFromFileHandle2(
            admin,
            handle,
            &mut length,
            Some(hash.as_mut_ptr()),
            None,
        )
    };
    let mut found = false;
    if hashed.is_ok() {
        // SAFETY: the context is open and the hash has `length` bytes.
        let entry = unsafe {
            CryptCATAdminEnumCatalogFromHash(admin, &hash[..length as usize], None, None)
        };
        if entry != 0 {
            found = true;
            // SAFETY: released once.
            let _ = unsafe { CryptCATAdminReleaseCatalogContext(admin, entry, 0) };
        }
    }
    // SAFETY: released once.
    let _ = unsafe { CryptCATAdminReleaseContext(admin, 0) };
    found
}

/// Whether the file is signed, and by whom when the signature is inside it.
pub fn check(path: &str) -> (Signed, String) {
    let (verdict, signer) = tools::signer_of(std::path::Path::new(path));
    match verdict {
        0 => (Signed::Yes, signer),
        // TRUST_E_NOSIGNATURE
        0x800b_0100 if in_catalog(path) => (Signed::Yes, "Listed in a Windows catalog".to_owned()),
        0x800b_0100 => (Signed::No, String::new()),
        _ => (Signed::Bad, signer),
    }
}

/// Checks files one after another on its own thread.
pub struct Checker {
    ask: mpsc::Sender<String>,
    answers: mpsc::Receiver<(String, (Signed, String))>,
    /// `None` while a file waits its turn.
    known: HashMap<String, Option<(Signed, String)>>,
}

impl Default for Checker {
    fn default() -> Self {
        let (ask, asked) = mpsc::channel::<String>();
        let (tell, answers) = mpsc::channel();
        std::thread::spawn(move || {
            for path in asked {
                let found = check(&path);
                if tell.send((path, found)).is_err() {
                    break;
                }
            }
        });
        Self {
            ask,
            answers,
            known: HashMap::new(),
        }
    }
}

impl Checker {
    /// What is known of this file now; asks for it if it was never asked.
    pub fn look(&mut self, path: &str) -> Option<(Signed, String)> {
        while let Ok((path, found)) = self.answers.try_recv() {
            self.known.insert(path, Some(found));
        }
        if let Some(found) = self.known.get(path) {
            return found.clone();
        }
        self.known.insert(path.to_owned(), None);
        let _ = self.ask.send(path.to_owned());
        None
    }
}

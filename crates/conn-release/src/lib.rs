//! Signing for releases. The private keys stay with whoever releases Conn.

use conn_core::update::{Release, hex};
use ed25519_dalek::{Signer as _, SigningKey as EdKey};
use ml_dsa::{KeyExport, Keypair, MlDsa65, Seed, SignatureEncoding, SigningKey};
use sha2::{Digest, Sha256};

/// The two private keys, each held as 32 random bytes.
pub struct Keys {
    pub ed25519: [u8; 32],
    pub mldsa: [u8; 32],
}

impl Keys {
    pub fn random() -> Result<Self, String> {
        let mut keys = Self {
            ed25519: [0; 32],
            mldsa: [0; 32],
        };
        getrandom::fill(&mut keys.ed25519).map_err(|e| e.to_string())?;
        getrandom::fill(&mut keys.mldsa).map_err(|e| e.to_string())?;
        Ok(keys)
    }

    fn mldsa_key(&self) -> SigningKey<MlDsa65> {
        SigningKey::<MlDsa65>::from_seed(&Seed::from(self.mldsa))
    }

    /// The two public keys to put into `conn-core/src/update.rs`.
    pub fn public(&self) -> (String, String) {
        let ed25519 = EdKey::from_bytes(&self.ed25519).verifying_key();
        let mldsa = self.mldsa_key().verifying_key().to_bytes();
        (hex(ed25519.as_bytes()), hex(&mldsa))
    }

    /// The release file for a program. `urls` holds one or more addresses with
    /// spaces between them.
    pub fn sign(&self, program: &[u8], version: &str, urls: &str, notes: &str) -> String {
        // Each value is one line.
        let line = |v: &str| v.replace(['\r', '\n'], " ");
        let release = Release {
            version: line(version),
            urls: urls.split_whitespace().map(str::to_owned).collect(),
            sha256: hex(&Sha256::digest(program)),
            notes: line(&notes.trim().replace("\r\n", "\n").replace('\n', "\\n")),
        };
        let message = release.to_signed();
        let ed25519 = EdKey::from_bytes(&self.ed25519).sign(message.as_bytes());
        let mldsa = self.mldsa_key().sign(message.as_bytes()).to_bytes();
        format!(
            "{message}ed25519={}\nmldsa={}\n",
            hex(&ed25519.to_bytes()),
            hex(&mldsa)
        )
    }
}

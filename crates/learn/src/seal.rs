//! Encrypts what is saved of conversations: AES-256-GCM, with a random key in
//! a file of its own that only this user can read. This protects a copy of the
//! database alone. It does not protect from someone who can read both files.

use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::Aead};
use anyhow::{Context, Result, anyhow};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
};

const NONCE: usize = 12;

pub struct Seal(Aes256Gcm);

impl Seal {
    /// The key in this file. It is made only if `new`, because text sealed
    /// with a lost key cannot be read with another.
    pub fn open(path: &Path, new: bool) -> Result<Self> {
        let key = match fs::read(path) {
            Ok(key) => key,
            Err(e) if new && e.kind() == ErrorKind::NotFound => {
                let mut key = vec![0; 32];
                getrandom::fill(&mut key).map_err(|e| anyhow!("no random numbers: {e}"))?;
                let mut options = fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                let mut file = options.open(path)?;
                file.write_all(&key)?;
                file.sync_all()?;
                key
            }
            Err(e) => {
                return Err(e).with_context(|| {
                    format!("the key of the saved chats, {}, is missing", path.display())
                });
            }
        };
        let cipher = Aes256Gcm::new_from_slice(&key)
            .map_err(|_| anyhow!("{} is not a key", path.display()))?;
        Ok(Self(cipher))
    }

    pub fn close(&self, data: impl AsRef<[u8]>) -> Result<Vec<u8>> {
        let mut out = vec![0; NONCE];
        getrandom::fill(&mut out).map_err(|e| anyhow!("no random numbers: {e}"))?;
        let sealed = self
            .0
            .encrypt(Nonce::from_slice(&out), data.as_ref())
            .map_err(|_| anyhow!("encrypting failed"))?;
        out.extend(sealed);
        Ok(out)
    }

    pub fn read(&self, sealed: &[u8]) -> Result<String> {
        Ok(String::from_utf8(self.read_bytes(sealed)?)?)
    }

    pub fn read_bytes(&self, sealed: &[u8]) -> Result<Vec<u8>> {
        let bad = || anyhow!("a saved chat cannot be read with the key in chats.key");
        let (nonce, data) = sealed.split_at_checked(NONCE).ok_or_else(bad)?;
        self.0
            .decrypt(Nonce::from_slice(nonce), data)
            .map_err(|_| bad())
    }
}

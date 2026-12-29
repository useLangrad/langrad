//! The key file of a backup: who may open it, and with what.

use crate::{
    Secret,
    crypt::{self, Key, Sealed},
    file::Info,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

const NAME: &str = "keys.json";
/// Without the key file every snapshot is lost, so it is kept twice.
const COPY: &str = "keys-copy.json";
const BIGGEST: u64 = 64 << 20;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub added: i64,
    pub removed: Option<i64>,
}

/// A snapshot made before the key changed. Its digest is kept, because a
/// removed device still knows the old key and could make others.
#[derive(Serialize, Deserialize, Clone)]
pub struct Closed {
    pub id: String,
    pub sha256: String,
    pub info: Info,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Old {
    pub generation: u32,
    key: String,
    pub snapshots: Vec<Closed>,
}

impl Old {
    pub fn new(generation: u32, key: &Key, snapshots: Vec<Closed>) -> Self {
        Self {
            generation,
            key: hex::encode(**key),
            snapshots,
        }
    }

    pub fn key(&self) -> Result<Key> {
        let mut key = Key::default();
        hex::decode_to_slice(&self.key, &mut *key).context("the key file is damaged")?;
        Ok(key)
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Deleted {
    pub id: String,
    pub parents: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Body {
    pub devices: Vec<Device>,
    pub old: Vec<Old>,
    pub deleted: Vec<Deleted>,
}

/// As it is on the disk. `generation` grows when the key changes, `revision`
/// at every change, so an older file is recognised.
#[derive(Serialize, Deserialize, Clone)]
pub struct Ring {
    pub vault: String,
    pub generation: u32,
    pub revision: u64,
    salt: String,
    rounds: u32,
    by_passphrase: Sealed,
    by_recovery: Sealed,
    body: Sealed,
}

impl Ring {
    /// A new key for `body`, and the recovery code that opens it.
    pub fn new(
        vault: String,
        (generation, revision): (u32, u64),
        passphrase: &str,
        rounds: u32,
        body: &Body,
    ) -> Result<(Self, Key, Zeroizing<String>)> {
        crypt::check_passphrase(passphrase)?;
        let key = crypt::new_key()?;
        let salt = hex::encode(crypt::random::<16>()?);
        let code = crypt::new_recovery_code()?;
        let about = format!("{vault}/{generation}");
        let mut ring = Self {
            by_passphrase: crypt::seal(
                &*crypt::from_passphrase(passphrase, &salt, rounds)?,
                "passphrase",
                &format!("{about}/{salt}/{rounds}"),
                &*key,
            )?,
            by_recovery: crypt::seal(
                crypt::read_recovery_code(&code)?.as_bytes(),
                "recovery code",
                &about,
                &*key,
            )?,
            body: crypt::seal(&*key, "devices", "", b"")?,
            vault,
            generation,
            revision,
            salt,
            rounds,
        };
        ring.set(&key, body)?;
        Ok((ring, key, code))
    }

    fn about(&self) -> String {
        format!("{}/{}/{}", self.vault, self.generation, self.revision)
    }

    fn set(&mut self, key: &Key, body: &Body) -> Result<()> {
        let plain = Zeroizing::new(serde_json::to_vec(body)?);
        self.body = crypt::seal(&**key, "devices", &self.about(), &plain)?;
        Ok(())
    }

    /// The same key with a changed body.
    pub fn next(&self, key: &Key, body: &Body) -> Result<Self> {
        let mut next = self.clone();
        next.revision += 1;
        next.set(key, body)?;
        Ok(next)
    }

    pub fn unlock(&self, secret: &Secret) -> Result<Key> {
        let about = format!("{}/{}", self.vault, self.generation);
        match secret {
            Secret::Passphrase(p) => crypt::unseal_key(
                &*crypt::from_passphrase(p, &self.salt, self.rounds)?,
                "passphrase",
                &format!("{about}/{}/{}", self.salt, self.rounds),
                &self.by_passphrase,
            )
            .context("the passphrase is wrong, or the backup was changed"),
            Secret::Recovery(c) => crypt::unseal_key(
                crypt::read_recovery_code(c)?.as_bytes(),
                "recovery code",
                &about,
                &self.by_recovery,
            )
            .context(
                "the recovery code is not the newest one for this backup, or the backup was changed",
            ),
        }
    }

    pub fn body(&self, key: &Key) -> Result<Body> {
        let plain = crypt::unseal(&**key, "devices", &self.about(), &self.body)
            .context("the key file of the backup was changed or damaged")?;
        Ok(serde_json::from_slice(&plain)?)
    }

    pub fn exists(dir: &Path) -> bool {
        [NAME, COPY]
            .iter()
            .any(|n| dir.join(n).symlink_metadata().is_ok())
    }

    pub fn load(dir: &Path) -> Result<Self> {
        for name in [NAME, COPY] {
            let Ok(raw) = read(&dir.join(name)) else {
                continue;
            };
            if let Ok(ring) = serde_json::from_slice::<Self>(&raw) {
                ensure!(
                    crypt::is_id(&ring.vault),
                    "the key file of the backup is damaged"
                );
                return Ok(ring);
            }
        }
        bail!(
            "there is no readable Langrad backup in {}; check that the disk or folder is connected",
            dir.display()
        )
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        let raw = serde_json::to_vec(self)?;
        for name in [NAME, COPY] {
            let new = dir.join(format!("{name}.new"));
            let _ = fs::remove_file(&new);
            let mut file =
                File::create_new(&new).with_context(|| format!("writing to {}", dir.display()))?;
            file.write_all(&raw)?;
            file.sync_all()?;
            fs::rename(&new, dir.join(name))?;
            crate::sync(dir)?;
        }
        Ok(())
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let kind = path.symlink_metadata()?;
    ensure!(
        kind.is_file() && kind.len() <= BIGGEST,
        "{} is not a key file",
        path.display()
    );
    let mut raw = Vec::new();
    File::open(path)?.take(BIGGEST).read_to_end(&mut raw)?;
    Ok(raw)
}

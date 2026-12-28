//! Safe updates. A release is a folder with `release.json` (the manifest),
//! `release.sig` (an Ed25519 signature over its exact bytes) and `files/`.
//!
//! On disk, below a folder that belongs to the updater:
//!
//! ```text
//! state.json              which version is installed and which was before it
//! current                 link to versions/VERSION/files; start programs here
//! versions/VERSION/       a release, as above
//! versions/.incoming      a release that is still being copied
//! ```
//!
//! `state.json` decides. It is replaced in one step, and only after the new
//! version passed its start check, so until then `current` stays on the old one.
//! Whatever a killed update leaves behind, `recover` finishes or removes.

pub mod make;

use anyhow::{Context, Result, bail, ensure};
use ring::signature::{ED25519, UnparsedPublicKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File, TryLockError},
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, symlink},
    path::{Path, PathBuf},
};

/// The public key that releases are checked with. There is no release key yet;
/// until its public half is put here, every update is refused.
const RELEASE_KEY: Option<[u8; 32]> = None;

pub const MANIFEST: &str = "release.json";
pub const SIGNATURE: &str = "release.sig";
const FORMAT: u32 = 1;
const MANIFEST_LIMIT: u64 = 4 << 20;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Manifest {
    pub format: u32,
    pub version: Version,
    /// Like `macos-aarch64`, see `platform`.
    pub platform: String,
    pub files: Vec<ReleaseFile>,
    /// The libraries and other parts inside the program.
    pub contents: Vec<Part>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ReleaseFile {
    /// Relative to `files/`, with `/` between folders.
    pub path: String,
    pub size: u64,
    pub sha256: String,
    pub executable: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    pub version: String,
    pub license: String,
}

/// The platform this program was built for.
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Every part must be a plain name, so a path cannot leave its folder.
fn plain_path(path: &str) -> bool {
    path.split('/').all(|name| {
        !name.is_empty()
            && !name.starts_with('.')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    })
}

impl Manifest {
    fn check(&self) -> Result<()> {
        ensure!(
            self.format == FORMAT,
            "release format {} is not known",
            self.format
        );
        // Versions that differ only in build data have no order.
        ensure!(
            self.version.build.is_empty(),
            "version {} has build data",
            self.version
        );
        ensure!(!self.files.is_empty(), "the release has no files");
        for f in &self.files {
            ensure!(plain_path(&f.path), "file name {:?} is not allowed", f.path);
        }
        Ok(())
    }
}

/// Supplies the bytes of `release.json`, `release.sig` and `files/...`.
pub trait Source: FnMut(&str) -> Result<Box<dyn Read>> {}
impl<F: FnMut(&str) -> Result<Box<dyn Read>>> Source for F {}

/// Reads a release from a local folder.
pub fn from_folder(dir: &Path) -> impl Source + use<> {
    let dir = dir.to_path_buf();
    move |name: &str| {
        let file = File::open(dir.join(name)).with_context(|| format!("{name} is missing"))?;
        Ok(Box::new(file) as Box<dyn Read>)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct State {
    pub current: Version,
    pub previous: Option<Version>,
    /// The newest version that was ever installed. After going back, releases
    /// older than this one are still refused.
    pub newest: Version,
}

pub struct Updater {
    root: PathBuf,
    key: [u8; 32],
    running: Version,
}

impl Updater {
    /// `root` is a folder only for the updater, `running` the version of this
    /// program.
    pub fn new(root: &Path, running: &str) -> Result<Self> {
        let key = RELEASE_KEY.context("this program has no release key, so it cannot update")?;
        Self::with_key(root, running, key)
    }

    fn with_key(root: &Path, running: &str, key: [u8; 32]) -> Result<Self> {
        Ok(Self {
            root: root.to_path_buf(),
            key,
            running: Version::parse(running).context("version of this program")?,
        })
    }

    /// What is installed, or None before the first update.
    pub fn state(&self) -> Result<Option<State>> {
        match fs::read(self.root.join("state.json")) {
            Ok(raw) => Ok(Some(
                serde_json::from_slice(&raw).context("state.json of the updater")?,
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Without this check, `recover` would remove a working version.
                ensure!(
                    self.root.join("current").symlink_metadata().is_err(),
                    "state.json of the updater is missing"
                );
                Ok(None)
            }
            Err(e) => Err(e).context("state.json of the updater"),
        }
    }

    /// Install a release. `starts` gets the folder with the new files and must
    /// fail if the program in it does not start. When this fails, `current`
    /// still leads to the old version.
    pub fn install(
        &self,
        mut open: impl Source,
        starts: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Version> {
        let _lock = self.lock()?;
        self.recover_locked()?;
        let (m, raw, sig) = self.read(&mut open)?;
        let old = self.state()?;
        self.check_newer(&m.version, old.as_ref())?;
        let result = (|| {
            let dir = self.stage(&m, &raw, &sig, &mut open)?;
            starts(&dir.join("files")).context("the new version did not start")?;
            self.switch(&State {
                current: m.version.clone(),
                previous: old.map(|s| s.current),
                newest: m.version.clone(),
            })
        })();
        if let Err(e) = result {
            // If this fails too, the next `recover` does it.
            self.recover_locked().with_context(|| format!("{e:#}"))?;
            // An error after the deciding step does not undo the update.
            if self.state()?.is_none_or(|s| s.current != m.version) {
                return Err(e);
            }
        }
        Ok(m.version)
    }

    /// Go back to the version before this one.
    pub fn rollback(&self) -> Result<Version> {
        let _lock = self.lock()?;
        self.recover_locked()?;
        let state = self.state()?.context("nothing is installed")?;
        let previous = state.previous.context("there is no previous version")?;
        self.verify(&previous)?;
        self.switch(&State {
            current: previous.clone(),
            previous: None,
            newest: state.newest,
        })?;
        Ok(previous)
    }

    /// Finish or undo an update that was killed, and remove what is no longer
    /// needed. Call this when the program starts.
    pub fn recover(&self) -> Result<()> {
        let _lock = self.lock()?;
        self.recover_locked()
    }

    /// Check the signature and every file of an installed version again.
    pub fn verify(&self, version: &Version) -> Result<()> {
        let mut open = from_folder(&self.version_dir(version));
        let (m, ..) = self.read(&mut open)?;
        ensure!(
            m.version == *version,
            "the folder of {version} holds {}",
            m.version
        );
        for f in &m.files {
            copy_checked(f, &mut open, &mut std::io::sink())?;
        }
        Ok(())
    }

    fn version_dir(&self, version: &Version) -> PathBuf {
        self.root.join("versions").join(version.to_string())
    }

    /// Only one update at a time. The system frees the lock of a killed process.
    fn lock(&self) -> Result<File> {
        fs::create_dir_all(self.root.join("versions"))?;
        let file = File::create(self.root.join(".lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => bail!("another update is running"),
            Err(TryLockError::Error(e)) => Err(e).context("locking the updater"),
        }
    }

    /// The manifest is parsed only after its signature was found right.
    fn read(&self, open: &mut impl Source) -> Result<(Manifest, Vec<u8>, Vec<u8>)> {
        let mut raw = Vec::new();
        open(MANIFEST)?
            .take(MANIFEST_LIMIT + 1)
            .read_to_end(&mut raw)?;
        ensure!(
            raw.len() as u64 <= MANIFEST_LIMIT,
            "the manifest is too big"
        );
        let mut sig = Vec::new();
        open(SIGNATURE)?.take(65).read_to_end(&mut sig)?;
        if UnparsedPublicKey::new(&ED25519, &self.key)
            .verify(&raw, &sig)
            .is_err()
        {
            bail!("the signature is wrong; the release was not accepted");
        }
        let m: Manifest = serde_json::from_slice(&raw).context("release manifest")?;
        m.check()?;
        ensure!(
            m.platform == platform(),
            "the release is for {}, this is {}",
            m.platform,
            platform()
        );
        Ok((m, raw, sig))
    }

    fn check_newer(&self, new: &Version, state: Option<&State>) -> Result<()> {
        let installed = state.map_or(&self.running, |s| (&s.current).max(&self.running));
        ensure!(
            new > installed,
            "version {new} is not newer than the installed {installed}"
        );
        if let Some(s) = state {
            ensure!(
                *new >= s.newest,
                "version {new} is older than {}, which was installed before",
                s.newest
            );
        }
        Ok(())
    }

    /// Copy a release in and check each file. It gets its real name only when
    /// it is complete.
    fn stage(
        &self,
        m: &Manifest,
        raw: &[u8],
        sig: &[u8],
        open: &mut impl Source,
    ) -> Result<PathBuf> {
        let staging = self.root.join("versions/.incoming");
        let files = staging.join("files");
        fs::create_dir_all(&files)?;
        let mut dirs = BTreeSet::from([staging.clone(), files.clone()]);
        for f in &m.files {
            let to = files.join(&f.path);
            for dir in to.ancestors().skip(1).take_while(|d| *d != files) {
                dirs.insert(dir.to_path_buf());
            }
            fs::create_dir_all(to.parent().context("file without a folder")?)?;
            // `create_new` also refuses names that are the same on this disk.
            let mut dst = File::options()
                .write(true)
                .create_new(true)
                .mode(if f.executable { 0o755 } else { 0o644 })
                .open(&to)
                .with_context(|| format!("creating {}", f.path))?;
            copy_checked(f, open, &mut dst)?;
            dst.sync_all()?;
        }
        write_synced(&staging.join(MANIFEST), raw)?;
        write_synced(&staging.join(SIGNATURE), sig)?;
        for dir in &dirs {
            sync_dir(dir)?;
        }
        let dest = self.version_dir(&m.version);
        fs::rename(&staging, &dest)?;
        sync_dir(&self.root.join("versions"))?;
        Ok(dest)
    }

    fn switch(&self, state: &State) -> Result<()> {
        self.write_state(state)?;
        self.point(&state.current)
    }

    /// The step that decides: before it the old version counts, after it the new.
    fn write_state(&self, state: &State) -> Result<()> {
        let new = self.root.join(".state-new");
        write_synced(&new, &serde_json::to_vec_pretty(state)?)?;
        fs::rename(&new, self.root.join("state.json"))?;
        sync_dir(&self.root)
    }

    /// Replace the `current` link in one step.
    fn point(&self, version: &Version) -> Result<()> {
        let new = self.root.join(".current-new");
        remove(&new)?;
        symlink(link_target(version), &new)?;
        fs::rename(&new, self.root.join("current"))?;
        sync_dir(&self.root)
    }

    fn recover_locked(&self) -> Result<()> {
        let state = self.state()?;
        if let Some(s) = &state {
            ensure!(
                self.version_dir(&s.current).join("files").is_dir(),
                "the installed version {} is missing",
                s.current
            );
            let link = fs::read_link(self.root.join("current")).ok();
            if link != Some(link_target(&s.current)) {
                self.point(&s.current)?;
            }
        }
        remove(&self.root.join(".state-new"))?;
        remove(&self.root.join(".current-new"))?;
        for entry in fs::read_dir(self.root.join("versions"))? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // Leave alone what the updater did not make.
            let unneeded = match Version::parse(&name) {
                Ok(v) => state
                    .as_ref()
                    .is_none_or(|s| s.current != v && s.previous.as_ref() != Some(&v)),
                Err(_) => name == ".incoming",
            };
            if unneeded {
                fs::remove_dir_all(entry.path())
                    .with_context(|| format!("removing {}", entry.path().display()))?;
            }
        }
        Ok(())
    }
}

fn link_target(version: &Version) -> PathBuf {
    PathBuf::from(format!("versions/{version}/files"))
}

/// Remove a file or link that may not be there.
fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    Ok(file.sync_all()?)
}

/// Make new names in a folder survive a power cut.
fn sync_dir(dir: &Path) -> Result<()> {
    Ok(File::open(dir)?.sync_all()?)
}

fn copy_checked(f: &ReleaseFile, open: &mut impl Source, dst: &mut dyn Write) -> Result<()> {
    // Never read past the declared size, whatever the source sends.
    let mut src = open(&format!("files/{}", f.path))?.take(f.size.saturating_add(1));
    let (size, digest) = copy_hashed(&mut src, dst)?;
    ensure!(
        size == f.size && digest == f.sha256,
        "{} does not match the manifest; the release was not accepted",
        f.path
    );
    Ok(())
}

fn copy_hashed(src: &mut dyn Read, dst: &mut dyn Write) -> Result<(u64, String)> {
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    let mut total = 0;
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        dst.write_all(&buf[..n])?;
        total += n as u64;
    }
    Ok((total, format!("{:x}", hash.finalize())))
}

#[cfg(test)]
mod tests;

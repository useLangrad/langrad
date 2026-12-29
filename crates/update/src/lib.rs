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
//!
//! The installers use this layout too. A Langrad that was put somewhere by hand
//! is never changed: it keeps its updates in the folder of Langrad, starts
//! first and hands over to the installed version. In both cases a new version
//! has to report that it works, see `launch`. If it does not, the one before it
//! is used again, and `data` gives that one its databases back.

pub mod data;
pub mod launch;
pub mod login;
pub mod make;
pub mod place;

use anyhow::{Context, Result, bail, ensure};
use ring::signature::{ED25519, UnparsedPublicKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

/// The public key that releases are checked with, as 64 hex digits, and the
/// https address of the folder with the files of the newest release. Both
/// are given when the program is built; without them every update is refused.
const RELEASE_KEY: Option<[u8; 32]> = match option_env!("LANGRAD_UPDATE_KEY") {
    Some(hex) if !hex.is_empty() => Some(key_from_hex(hex.as_bytes())),
    _ => None,
};
const ADDRESS: Option<&str> = match option_env!("LANGRAD_UPDATE_URL") {
    Some(address) if !address.is_empty() => Some(address),
    _ => None,
};

const fn key_from_hex(hex: &[u8]) -> [u8; 32] {
    assert!(
        hex.len() == 64,
        "LANGRAD_UPDATE_KEY must have 64 hex digits"
    );
    let mut key = [0; 32];
    let mut i = 0;
    while i < 64 {
        let digit = match hex[i] {
            c @ b'0'..=b'9' => c - b'0',
            c @ b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("LANGRAD_UPDATE_KEY must have 64 hex digits, a to f in small letters"),
        };
        key[i / 2] = key[i / 2] << 4 | digit;
        i += 1;
    }
    key
}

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
    /// What is new, for the user to read before saying yes
    #[serde(default)]
    pub changes: String,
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

fn not_set_up() -> String {
    format!(
        "Langrad cannot look for updates by itself yet. {}",
        place::Place::here().how_to_update()
    )
}

/// Every part must be a plain name, so a path cannot leave its folder.
pub(crate) fn plain_path(path: &str) -> bool {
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

/// The largest archive that is accepted, and the most that comes out of it
const ARCHIVE_LIMIT: u64 = 1 << 30;
const UNPACKED_LIMIT: u64 = 4 << 30;

/// Downloads a release for this platform: `langrad-PLATFORM.json`, `.sig` and,
/// once a file is asked for, `.tar.gz`. `scratch` is a folder only for this,
/// and is removed at the end. `got` is told how many bytes of the archive came.
pub fn from_web<G: Fn(u64) + Clone + 'static>(
    address: &str,
    scratch: &Path,
    got: G,
) -> Result<impl Source + use<G>> {
    let here = address.starts_with("http://127.0.0.1:");
    ensure!(
        here || address.starts_with("https://"),
        "the address for updates must start with https://"
    );
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(!here)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(3600)))
        .build()
        .into();
    let base = format!("{}/langrad-{}", address.trim_end_matches('/'), platform());
    let scratch = Scratch(scratch.to_path_buf());
    let mut unpacked = false;
    Ok(move |name: &str| {
        let fetch = |end: &str| {
            let answer = agent.get(format!("{base}.{end}")).call();
            if let Err(ureq::Error::StatusCode(404)) = answer {
                bail!(
                    "the newest release has nothing that Langrad can install by itself here. {}",
                    place::Place::here().how_to_update()
                );
            }
            let answer = answer.context(
                "updates cannot be reached; check the connection and try again. Langrad works \
                 without it",
            )?;
            anyhow::Ok(answer.into_body().into_reader())
        };
        match name {
            MANIFEST => return Ok(Box::new(fetch("json")?) as Box<dyn Read>),
            SIGNATURE => return Ok(Box::new(fetch("sig")?)),
            _ => {}
        }
        if !unpacked {
            scratch.clear()?;
            private_folder(&scratch.0)?;
            // Nothing in the archive is trusted: `install` checks each file
            // against the signed list when it copies it.
            unpack(
                Counted {
                    from: fetch("tar.gz")?.take(ARCHIVE_LIMIT),
                    got: got.clone(),
                },
                &scratch.0,
            )
            .context("the download is not complete or damaged; try again")?;
            unpacked = true;
        }
        from_folder(&scratch.0)(name)
    })
}

/// Only normal files with plain names come out; everything else is left.
fn unpack(archive: impl Read, to: &Path) -> Result<()> {
    let packed = flate2::read::GzDecoder::new(archive).take(UNPACKED_LIMIT);
    let mut archive = tar::Archive::new(packed);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let name = name.strip_prefix("./").unwrap_or(&name);
        if !entry.header().entry_type().is_file()
            || !name.starts_with("files/")
            || !plain_path(name)
        {
            continue;
        }
        let path = to.join(name);
        fs::create_dir_all(path.parent().context("file without a folder")?)?;
        let mut file = File::create_new(&path).with_context(|| format!("creating {name}"))?;
        std::io::copy(&mut entry, &mut file)?;
    }
    Ok(())
}

struct Scratch(PathBuf);

impl Scratch {
    fn clear(&self) -> Result<()> {
        match fs::remove_dir_all(&self.0) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("removing {}", self.0.display()))
            }
            _ => Ok(()),
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = self.clear();
    }
}

struct Counted<R, G> {
    from: R,
    got: G,
}

impl<R: Read, G: Fn(u64)> Read for Counted<R, G> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.from.read(buf)?;
        (self.got)(n as u64);
        Ok(n)
    }
}

/// Whether the installed version has shown that it works.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Trial {
    #[default]
    Passed,
    New,
    /// Was started once and has not reported back
    Started,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct State {
    /// None is the Langrad that was put somewhere by hand. The installers do
    /// not know None, and in their folder it is never written.
    pub current: Option<Version>,
    /// What going back leads to, with the same meaning of None
    pub previous: Option<Version>,
    /// The newest version that was ever installed. After going back, releases
    /// older than this one are still refused.
    pub newest: Version,
    #[serde(default)]
    pub trial: Trial,
    /// This version was left, and what it did to the databases has not been
    /// taken back yet.
    #[serde(default)]
    pub left: Option<Version>,
    #[serde(default)]
    pub last: Option<Event>,
}

/// The last thing that happened, for the user.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Event {
    pub at: i64,
    pub note: String,
}

/// A newer release, as the user sees it before saying yes.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Offer {
    pub version: Version,
    pub changes: String,
    pub bytes: u64,
    /// Libraries that differ, if the installed version came as a release
    pub parts: Vec<String>,
    /// Stands for exactly this release, and has to be given to `install`
    pub approval: String,
}

/// What to start.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// The program that asks
    Own,
    Release {
        version: Version,
        files: PathBuf,
        trial: bool,
    },
}

pub struct Updater {
    home: PathBuf,
    root: PathBuf,
    /// The updates belong to a Langrad that was put somewhere by hand.
    by_hand: bool,
    /// This program is one of the installed versions.
    inside: bool,
    key: [u8; 32],
    running: Version,
}

impl Updater {
    /// `home` is the folder of Langrad with the user's data, `running` the
    /// version of this program.
    pub fn new(home: &Path, running: &str) -> Result<Self> {
        let place = place::Place::here();
        ensure!(place.can_update(), "{}", place.how_to_update());
        let key = RELEASE_KEY.with_context(not_set_up)?;
        let own = home.join("updates");
        let (root, inside) = match installed_in(launch::program()) {
            Some(root) => (root, true),
            None => (own.clone(), false),
        };
        let by_hand = own
            .canonicalize()
            .map_or(!inside, |own| own == root || !inside);
        Self::with_key(home, &root, by_hand, inside, running, key)
    }

    /// Where releases come from.
    pub fn address() -> Result<&'static str> {
        ADDRESS.with_context(not_set_up)
    }

    fn with_key(
        home: &Path,
        root: &Path,
        by_hand: bool,
        inside: bool,
        running: &str,
        key: [u8; 32],
    ) -> Result<Self> {
        Ok(Self {
            home: home.to_path_buf(),
            root: root.to_path_buf(),
            by_hand,
            inside,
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

    /// The release at this source, or None if it is not newer.
    pub fn look(&self, mut open: impl Source) -> Result<Option<Offer>> {
        let (m, raw, _) = self.read(&mut open)?;
        let state = self.state()?;
        if self.check_newer(&m.version, state.as_ref()).is_err() {
            return Ok(None);
        }
        let installed = state
            .and_then(|s| s.current)
            .and_then(|v| self.read(&mut from_folder(&self.version_dir(&v))).ok())
            .map(|(m, ..)| m.contents);
        Ok(Some(Offer {
            version: m.version,
            changes: m.changes,
            bytes: m.files.iter().fold(0, |n, f| n.saturating_add(f.size)),
            parts: installed.map_or(vec![], |old| differences(&old, &m.contents)),
            approval: approval(&raw),
        }))
    }

    /// Install the release the user said yes to. `starts` gets the folder with
    /// the new files and must fail if the program in it does not start. When
    /// this fails, the old version stays in use.
    pub fn install(
        &self,
        mut open: impl Source,
        yes: &str,
        starts: impl FnOnce(&Path) -> Result<()>,
        now: i64,
    ) -> Result<Version> {
        let _lock = self.lock()?;
        self.recover_locked()?;
        let (m, raw, sig) = self.read(&mut open)?;
        ensure!(
            yes == approval(&raw),
            "not approved: this is not the release you said yes to. Look for updates again"
        );
        let old = self.state()?;
        self.check_newer(&m.version, old.as_ref())?;
        let result = (|| {
            let dir = self.stage(&m, &raw, &sig, &mut open)?;
            starts(&dir.join("files")).context("the new version did not start")?;
            self.switch(&State {
                current: Some(m.version.clone()),
                // A newer Langrad may have been put there by hand since.
                previous: old
                    .as_ref()
                    .and_then(|s| s.current.clone())
                    .filter(|v| !self.by_hand || *v >= self.running),
                newest: m.version.clone(),
                trial: Trial::New,
                left: old.and_then(|s| s.left),
                last: Some(Event {
                    at: now,
                    note: format!("Version {} was installed", m.version),
                }),
            })
        })();
        if let Err(e) = result {
            // If this fails too, the next `recover` does it.
            self.recover_locked().with_context(|| format!("{e:#}"))?;
            // An error after the deciding step does not undo the update.
            if self
                .state()?
                .is_none_or(|s| s.current.as_ref() != Some(&m.version))
            {
                return Err(e);
            }
        }
        Ok(m.version)
    }

    /// What `go_back` leads to; the inner None is the Langrad put there by hand.
    pub fn back(&self) -> Result<Option<Option<Version>>> {
        Ok(self
            .state()?
            .filter(|s| s.current.is_some() && (s.previous.is_some() || self.by_hand))
            .map(|s| s.previous))
    }

    /// Go back to the version before this one, because the user wants to.
    /// The databases follow at the next start.
    pub fn go_back(&self, now: i64) -> Result<Option<Version>> {
        let _lock = self.lock()?;
        self.recover_locked()?;
        let state = self.state()?.context("no update is installed")?;
        let from = state.current.context("no update is installed")?;
        ensure!(
            self.by_hand || state.previous.is_some(),
            "there is no earlier version to go back to"
        );
        if let Some(previous) = &state.previous {
            self.verify(previous)?;
        }
        self.switch(&State {
            current: state.previous.clone(),
            previous: None,
            newest: state.newest,
            trial: Trial::Passed,
            last: Some(Event {
                at: now,
                note: format!("You went back from version {from}"),
            }),
            left: Some(from),
        })?;
        Ok(state.previous)
    }

    /// The installed version did not work: use the one before it, or the one
    /// that was put there by hand. False if there is nothing to go back to.
    fn give_up(&self, version: &Version, why: &str, now: i64) -> Result<bool> {
        let state = self.state()?.context("no update is installed")?;
        if state.current.as_ref() != Some(version) {
            return Ok(true);
        }
        let previous = state.previous.clone().filter(|v| self.verify(v).is_ok());
        let used = match &previous {
            Some(v) => format!("version {v}"),
            None if self.by_hand => "the version you installed yourself".into(),
            None => {
                self.write_state(&State {
                    trial: Trial::Passed,
                    last: Some(Event {
                        at: now,
                        note: format!(
                            "Version {version} {why}, and there is no earlier version to go back \
                             to. If it does not work, install Langrad again; your data stays"
                        ),
                    }),
                    ..state
                })?;
                return Ok(false);
            }
        };
        self.switch(&State {
            current: previous,
            previous: None,
            newest: state.newest,
            trial: Trial::Passed,
            left: Some(version.clone()),
            last: Some(Event {
                at: now,
                note: format!("Version {version} {why}, so {used} is used again"),
            }),
        })?;
        Ok(true)
    }

    /// Decide what to start. A version that was started before and never
    /// reported back is given up here, and the databases are taken back to the
    /// version that will be used.
    pub fn next(&self, now: i64) -> Result<Next> {
        let _lock = self.lock()?;
        self.recover_locked()?;
        loop {
            let Some(mut state) = self.state()? else {
                return Ok(Next::Own);
            };
            self.settle_locked(&mut state, now)?;
            // Outside the updater's folder, a newer program wins.
            let Some(version) = state
                .current
                .clone()
                .filter(|v| self.inside || *v > self.running)
            else {
                return Ok(Next::Own);
            };
            let own = self.inside && version == self.running;
            let wrong = if state.trial == Trial::Started {
                Some("did not start properly")
            } else if self.verify(&version).is_err() {
                Some("was damaged")
            } else {
                None
            };
            if let Some(why) = wrong {
                if self.give_up(&version, why, now)? {
                    continue;
                }
                ensure!(
                    own,
                    "version {version} {why}, and there is no earlier version. Install Langrad \
                     again; your data stays"
                );
                return Ok(Next::Own);
            }
            let trial = state.trial == Trial::New;
            if trial {
                state.trial = Trial::Started;
                self.write_state(&state)?;
            }
            if own {
                return Ok(Next::Own);
            }
            return Ok(Next::Release {
                files: self.version_dir(&version).join("files"),
                version,
                trial,
            });
        }
    }

    /// Take the databases back after the user went back, for a Langrad that
    /// is started without `next`.
    pub fn settle(&self, now: i64) -> Result<()> {
        // Without the lock first: a download can hold it for a long time.
        if self.state()?.is_none_or(|s| s.left.is_none()) {
            return Ok(());
        }
        let _lock = self.lock()?;
        match self.state()? {
            Some(mut state) => self.settle_locked(&mut state, now),
            None => Ok(()),
        }
    }

    fn settle_locked(&self, state: &mut State, now: i64) -> Result<()> {
        let Some(left) = &state.left else {
            return Ok(());
        };
        match data::take_back(&self.home, &left.to_string(), now) {
            Ok(()) => state.left = None,
            // The program that starts sees that the databases are too new for
            // it and says so.
            Err(e) => {
                state.last = Some(Event {
                    at: now,
                    note: format!(
                        "The saved data could not be taken back from version {left}: {e:#}"
                    ),
                });
            }
        }
        self.write_state(state)
    }

    /// The version that is running works. Called by that version itself.
    pub fn works(&self) -> Result<()> {
        if self.state()?.is_none_or(|s| s.trial == Trial::Passed) {
            return Ok(());
        }
        self.set_trial(&self.running, Trial::Passed)
    }

    fn set_trial(&self, version: &Version, trial: Trial) -> Result<()> {
        let _lock = self.lock()?;
        if let Some(mut s) = self.state()?
            && s.current.as_ref() == Some(version)
            && s.trial != trial
        {
            s.trial = trial;
            self.write_state(&s)?;
        }
        Ok(())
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
        // A program that is being started shares the lock for an instant.
        launch::lock(&self.root.join(".lock"), Duration::from_secs(1))?
            .context("another update is running")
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
        let installed = state
            .and_then(|s| s.current.as_ref())
            .map_or(&self.running, |v| v.max(&self.running));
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
            let mut options = File::options();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(
                &mut options,
                if f.executable { 0o755 } else { 0o644 },
            );
            let mut dst = options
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
        self.point(state.current.as_ref())
    }

    /// The step that decides: before it the old version counts, after it the new.
    fn write_state(&self, state: &State) -> Result<()> {
        let new = self.root.join(".state-new");
        write_synced(&new, &serde_json::to_vec_pretty(state)?)?;
        fs::rename(&new, self.root.join("state.json"))?;
        sync_dir(&self.root)
    }

    /// Replace the `current` link in one step.
    #[cfg(unix)]
    fn point(&self, version: Option<&Version>) -> Result<()> {
        let link = self.root.join("current");
        let Some(version) = version else {
            remove(&link)?;
            return sync_dir(&self.root);
        };
        if fs::read_link(&link).ok() == Some(link_target(version)) {
            return Ok(());
        }
        let new = self.root.join(".current-new");
        remove(&new)?;
        std::os::unix::fs::symlink(link_target(version), &new)?;
        fs::rename(&new, link)?;
        sync_dir(&self.root)
    }

    /// Windows lets everybody make a junction, but it cannot be replaced in one
    /// step. `recover` makes it again after a kill.
    #[cfg(not(unix))]
    fn point(&self, version: Option<&Version>) -> Result<()> {
        let link = self.root.join("current");
        let target = version.map(|v| self.version_dir(v).join("files"));
        if link.symlink_metadata().is_ok() {
            if target.is_some()
                && link.canonicalize().ok() == target.as_ref().and_then(|t| t.canonicalize().ok())
            {
                return Ok(());
            }
            // Removes only the link.
            fs::remove_dir(&link).context("replacing the link to the version in use")?;
        }
        let Some(target) = target else {
            return Ok(());
        };
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "mklink", "/J"]).arg(&link).arg(&target);
        let done = no_console(&mut command).output()?;
        ensure!(
            done.status.success(),
            "the link to the version in use could not be made"
        );
        Ok(())
    }

    fn recover_locked(&self) -> Result<()> {
        let state = self.state()?;
        if let Some(s) = &state {
            // A missing version is noticed by `next`, which can go back.
            self.point(s.current.as_ref())?;
        }
        remove(&self.root.join(".state-new"))?;
        remove(&self.root.join(".current-new"))?;
        for entry in fs::read_dir(self.root.join("versions"))? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // Leave alone what the updater did not make.
            let unneeded = match Version::parse(&name) {
                Ok(v) => state.as_ref().is_none_or(|s| {
                    s.current.as_ref() != Some(&v) && s.previous.as_ref() != Some(&v)
                }),
                Err(_) => name == ".incoming",
            };
            if unneeded {
                let removed = fs::remove_dir_all(entry.path());
                // Windows keeps the files of a program that still runs. They
                // are removed the next time.
                if !cfg!(windows) || name == ".incoming" {
                    removed.with_context(|| format!("removing {}", entry.path().display()))?;
                }
            }
        }
        Ok(())
    }
}

/// Stands for exactly one manifest.
fn approval(raw: &[u8]) -> String {
    Sha256::digest(raw)[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn differences(old: &[Part], new: &[Part]) -> Vec<String> {
    let list = |parts: &[Part]| -> BTreeSet<(String, String)> {
        parts
            .iter()
            .map(|p| (p.name.clone(), p.version.clone()))
            .collect()
    };
    let (old, new) = (list(old), list(new));
    let names: BTreeSet<&String> = old.symmetric_difference(&new).map(|(n, _)| n).collect();
    let versions = |all: &BTreeSet<(String, String)>, name: &String| {
        let found: Vec<_> = all
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .collect();
        if found.is_empty() {
            "none".into()
        } else {
            found.join(", ")
        }
    };
    names
        .into_iter()
        .map(|n| format!("{n} {} -> {}", versions(&old, n), versions(&new, n)))
        .collect()
}

/// The folder of the updater, if this program is `versions/VERSION/files/...`
/// in it.
fn installed_in(program: &Path) -> Option<PathBuf> {
    program.ancestors().skip(1).find_map(|files| {
        let version = files.parent()?;
        let versions = version.parent()?;
        let root = versions.parent()?;
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        (name(files)? == "files"
            && Version::parse(&name(version)?).is_ok()
            && name(versions)? == "versions"
            && root.join("state.json").is_file())
        .then(|| root.to_path_buf())
    })
}

#[cfg(unix)]
fn link_target(version: &Version) -> PathBuf {
    PathBuf::from(format!("versions/{version}/files"))
}

/// The folder of Langrad, the same for every program of it.
pub fn home() -> Result<PathBuf> {
    if let Some(h) = std::env::var_os("LANGRAD_HOME") {
        return Ok(h.into());
    }
    Ok(std::env::home_dir()
        .context("no home folder found; set LANGRAD_HOME")?
        .join(".langrad"))
}

/// Make a folder that other users of this computer cannot look into.
pub fn private_folder(folder: &Path) -> Result<()> {
    let mut new = fs::DirBuilder::new();
    new.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut new, 0o700);
    new.create(folder)
        .with_context(|| format!("making {}", folder.display()))
}

/// Replace a small private file in one step.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut name = path.file_name().context("no file name")?.to_os_string();
    name.push(format!(".{}.new", std::process::id()));
    let new = path.with_file_name(name);
    let mut options = File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(&new)
        .with_context(|| format!("writing {}", path.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&new, path).with_context(|| format!("writing {}", path.display()))?;
    sync_dir(path.parent().context("no folder")?)
}

/// The day (counted from 1970) and the minute of that day on the user's clock.
pub fn local_time(now: i64) -> (i64, u32) {
    use chrono::{Datelike, Local, TimeZone, Timelike};
    match Local.timestamp_opt(now, 0).earliest() {
        Some(t) => (
            t.num_days_from_ce() as i64 - 719_163,
            t.hour() * 60 + t.minute(),
        ),
        None => (now.div_euclid(86_400), now.rem_euclid(86_400) as u32 / 60),
    }
}

/// Keep Windows from opening a black window for a program without one.
pub fn no_console(command: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0800_0000);
    command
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

/// Make new names in a folder survive a power cut. Windows cannot open a
/// folder for that and does it by itself.
fn sync_dir(dir: &Path) -> Result<()> {
    if cfg!(unix) {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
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

#[cfg(all(test, unix))]
mod tests;

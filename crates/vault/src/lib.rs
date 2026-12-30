//! An encrypted backup of what a person's workers know, in any folder they
//! choose. Nothing is copied until they set it up, and everything is encrypted
//! on this computer before it is written there.
//!
//! # Format
//!
//! The folder `langrad-backup` holds `keys.json` (with a copy) and one file
//! for each snapshot. Only known methods are used, and only put together here:
//! AES-256-GCM, HKDF-SHA256, PBKDF2-HMAC-SHA256 and the STREAM construction.
//!
//! - The backup has one random key. `keys.json` holds it twice: encrypted with
//!   a key derived from the passphrase (PBKDF2, with its salt and number of
//!   rounds stored beside it), and with one derived from a random recovery
//!   code (HKDF). It also holds, encrypted with the backup key, the list of
//!   devices, deleted snapshots and earlier backup keys.
//! - Each snapshot has its own random key, encrypted with the backup key.
//! - A snapshot's contents are cut into chunks of 1 MiB. The nonce of each
//!   holds its position and whether it is the last, and each is bound to the
//!   header with the ids. So chunks cannot be changed, moved, exchanged with
//!   another snapshot, left out or added.
//! - Removing a device makes a new backup key. The digests of all snapshots
//!   made before are kept, so the removed device cannot add others.
//!
//! What stays visible to anyone who sees the folder: how many snapshots there
//! are, how big they are, and when the files changed.
//!
//! An older state of the whole folder is recognised by a computer that has
//! seen a newer one. A computer that opens the backup for the first time has
//! nothing to compare with.

mod crypt;
mod file;
mod home;
mod ring;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use crypt::Key;
use file::Info;
use ring::{Body, Closed, Deleted, Old, Ring};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};
use zeroize::Zeroizing;

pub use home::{Entry, Model};
pub use ring::Device;

/// To be shown wherever a device can be removed.
pub const REMOVAL_NOTE: &str = "Removing a computer stops it from opening snapshots made from now on. \
It cannot take back anything: whatever that computer already downloaded or restored stays readable there. \
It may also still open the snapshots made until now, for as long as it can reach the backup folder. \
So take away its access to the folder too, and delete old snapshots you do not need. \
Your other computers will ask for the new passphrase once.";

const FOLDER: &str = "langrad-backup";
const END: &str = ".snapshot";

pub enum Secret<'a> {
    Passphrase(&'a str),
    Recovery(&'a str),
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub id: String,
    pub device_name: String,
    #[serde(flatten)]
    pub info: Info,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct History {
    /// Newest first
    pub snapshots: Vec<Snapshot>,
    /// Those nothing continues. More than one means that computers changed
    /// things at the same time; both versions are kept.
    pub newest: Vec<String>,
    /// Known to have existed, but not in the folder now
    pub missing: Vec<String>,
    /// Files that were not accepted, and why
    pub refused: Vec<(String, String)>,
}

impl History {
    pub fn is_conflict(&self) -> bool {
        self.newest.len() > 1
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Restored {
    pub snapshot: Snapshot,
    pub folder: PathBuf,
    pub files: Vec<Entry>,
}

/// A backup folder opened with the right key.
struct Opened {
    dir: PathBuf,
    ring: Ring,
    body: Body,
    key: Key,
}

/// A month
const MOST_HOURS: u32 = 720;

/// Snapshots that are made without asking
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Timer {
    pub hours: u32,
    pub next: i64,
    /// Why the last one failed
    pub error: Option<String>,
}

/// This computer's part in a backup.
pub struct Vault {
    home: PathBuf,
    db: Connection,
}

struct Here {
    vault: String,
    folder: String,
    device: String,
    key: Key,
    generation: u32,
    revision: u64,
}

fn rounds() -> u32 {
    if cfg!(test) {
        crypt::FEWEST_ROUNDS
    } else {
        crypt::measured_rounds()
    }
}

fn sync(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// One change at a time. The system frees the lock of a stopped program.
fn lock(dir: &Path) -> Result<File> {
    let file = File::create(dir.join(".lock"))
        .with_context(|| format!("the backup folder {} cannot be written to", dir.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => {
            bail!("the backup is being changed right now; try again in a moment")
        }
        Err(TryLockError::Error(e)) => Err(e).context("locking the backup folder"),
    }
}

fn database(home: &Path) -> Result<Connection> {
    learn::open_private(
        &home.join("vault.db"),
        &[
            "CREATE TABLE here (
               one INTEGER PRIMARY KEY CHECK (one = 1),
               vault TEXT NOT NULL,
               folder TEXT NOT NULL,
               device TEXT NOT NULL,
               key BLOB NOT NULL,
               generation INTEGER NOT NULL,
               revision INTEGER NOT NULL
           );
           -- every snapshot this computer has seen in the folder
           CREATE TABLE seen (
               id TEXT PRIMARY KEY,
               device TEXT NOT NULL,
               number INTEGER NOT NULL
           );
           -- the snapshots that the data here already contains
           CREATE TABLE base (id TEXT PRIMARY KEY, vault TEXT NOT NULL);",
            "CREATE TABLE timer (
               one INTEGER PRIMARY KEY CHECK (one = 1),
               hours INTEGER NOT NULL,
               next INTEGER NOT NULL,
               error TEXT
           );",
        ],
    )
}

/// Opens `vault.db` and brings it to the form of this version, also when no
/// backup is set up. It sets up none.
pub fn open_store(home: &Path) -> Result<()> {
    database(home).map(|_| ())
}

fn here(db: &Connection) -> Result<Option<Here>> {
    let row = db
        .query_row(
            "SELECT vault, folder, device, key, generation, revision FROM here",
            [],
            |r| {
                Ok(Here {
                    vault: r.get(0)?,
                    folder: r.get(1)?,
                    device: r.get(2)?,
                    key: Zeroizing::new(r.get(3)?),
                    generation: r.get(4)?,
                    revision: r.get(5)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty() && name.len() <= 100 && !name.chars().any(char::is_control),
        "give this computer a name of up to 100 letters"
    );
    Ok(())
}

/// The chosen folder must exist, so that a disk that is not connected is
/// noticed, and be apart from what is backed up.
fn chosen(home: &Path, folder: &Path) -> Result<PathBuf> {
    let folder = fs::canonicalize(folder)
        .with_context(|| format!("the folder {} was not found", folder.display()))?;
    ensure!(folder.is_dir(), "{} is not a folder", folder.display());
    let inside = fs::canonicalize(home).is_ok_and(|h| folder.starts_with(h));
    ensure!(
        !inside,
        "choose a folder outside of {}, best on another disk",
        home.display()
    );
    folder
        .to_str()
        .context("the name of the folder has letters this app cannot store")?;
    Ok(folder)
}

/// Set up a new backup in `folder`. Returns the recovery code, which is stored
/// nowhere and must be shown to the person once.
pub fn create(
    home: &Path,
    folder: &Path,
    passphrase: &str,
    device_name: &str,
    now: i64,
) -> Result<Zeroizing<String>> {
    check_name(device_name)?;
    crypt::check_passphrase(passphrase)?;
    let mut db = database(home)?;
    ensure!(
        here(&db)?.is_none(),
        "this computer already has a backup; leave it first to start another"
    );
    let folder = chosen(home, folder)?;
    let dir = folder.join(FOLDER);
    fs::create_dir_all(&dir)?;
    let _lock = lock(&dir)?;
    ensure!(
        !Ring::exists(&dir),
        "there is already a backup in this folder; join it with its passphrase"
    );
    let device = crypt::new_id()?;
    let body = Body {
        devices: vec![Device {
            id: device.clone(),
            name: device_name.into(),
            added: now,
            removed: None,
        }],
        ..Body::default()
    };
    let (ring, key, code) = Ring::new(crypt::new_id()?, (1, 1), passphrase, rounds(), &body)?;
    ring.save(&dir)?;
    save_here(&mut db, &folder, &device, &ring, &key)?;
    Ok(code)
}

/// Let this computer use the backup in `folder`. Also needed once after the
/// passphrase changed or the folder moved.
pub fn enrol(
    home: &Path,
    folder: &Path,
    secret: &Secret,
    device_name: &str,
    now: i64,
) -> Result<Vault> {
    check_name(device_name)?;
    let folder = chosen(home, folder)?;
    let dir = folder.join(FOLDER);
    let mut ring = Ring::load(&dir)?;
    let mut key = ring.unlock(secret)?;
    let _lock = lock(&dir)?;
    // It may have changed before the lock was taken.
    let newest = Ring::load(&dir)?;
    if newest.generation != ring.generation || newest.vault != ring.vault {
        key = newest.unlock(secret)?;
    }
    ring = newest;
    let mut body = ring.body(&key)?;
    let mut db = database(home)?;
    let known = here(&db)?;
    if let Some(known) = &known {
        ensure!(
            known.vault == ring.vault,
            "this computer already has another backup; leave it first"
        );
        check_age(known, &ring)?;
    }
    let listed = known.map(|k| k.device).filter(|id| {
        body.devices
            .iter()
            .any(|d| d.id == *id && d.removed.is_none())
    });
    let device = match listed {
        Some(id) => id,
        None => {
            let id = crypt::new_id()?;
            body.devices.push(Device {
                id: id.clone(),
                name: device_name.into(),
                added: now,
                removed: None,
            });
            ring = ring.next(&key, &body)?;
            ring.save(&dir)?;
            id
        }
    };
    save_here(&mut db, &folder, &device, &ring, &key)?;
    Vault::open(home)
}

fn save_here(
    db: &mut Connection,
    folder: &Path,
    device: &str,
    ring: &Ring,
    key: &Key,
) -> Result<()> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute("DELETE FROM base WHERE vault != ?1", [&ring.vault])?;
    tx.execute(
        "INSERT OR REPLACE INTO here (one, vault, folder, device, key, generation, revision)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            ring.vault,
            folder.to_str(),
            device,
            &key[..],
            ring.generation,
            ring.revision
        ],
    )?;
    tx.commit()?;
    Ok(())
}

fn check_age(here: &Here, ring: &Ring) -> Result<()> {
    ensure!(
        (ring.generation, ring.revision) >= (here.generation, here.revision),
        "the backup folder is older than what this computer has seen; \
         wait until it has finished syncing, or put the newest version back"
    );
    Ok(())
}

/// Open with a secret alone, without joining.
fn open_with(folder: &Path, secret: &Secret) -> Result<Opened> {
    let dir = folder.join(FOLDER);
    let ring = Ring::load(&dir)?;
    let key = ring.unlock(secret)?;
    let body = ring.body(&key)?;
    Ok(Opened {
        dir,
        ring,
        body,
        key,
    })
}

/// What is in the backup in `folder`, for a computer that has not joined it.
pub fn look(folder: &Path, secret: &Secret) -> Result<History> {
    open_with(folder, secret)?.history(&BTreeSet::new())
}

/// Restore on a computer that has not joined the backup. `to` must not exist.
pub fn restore(folder: &Path, secret: &Secret, id: &str, to: &Path) -> Result<Restored> {
    open_with(folder, secret)?.restore(id, to)
}

impl Opened {
    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}{END}"))
    }

    fn is_deleted(&self, id: &str) -> bool {
        self.body.deleted.iter().any(|d| d.id == id)
    }

    /// Open a snapshot and find the key and facts to trust for it.
    fn find(&self, id: &str) -> Result<(file::Snapshot, Key, Snapshot)> {
        ensure!(crypt::is_id(id), "{id:?} is not the id of a snapshot");
        ensure!(!self.is_deleted(id), "this snapshot was deleted");
        let path = self.path(id);
        let kind = path
            .symlink_metadata()
            .context("this snapshot is not in the backup folder")?;
        ensure!(kind.is_file(), "it is a link or a folder, not a snapshot");
        let file = file::Snapshot::open(File::open(&path)?)?;
        let header = &file.header;
        ensure!(
            header.id == id && header.vault == self.ring.vault,
            "it was exchanged with another snapshot"
        );
        let (key, info) = if header.generation == self.ring.generation {
            let info = file.info(&self.key)?;
            let active = self
                .body
                .devices
                .iter()
                .any(|d| d.id == info.device && d.removed.is_none());
            ensure!(active, "it was made by a computer that is not on the list");
            (self.key.clone(), info)
        } else {
            let (old, closed) = self
                .closed(id)
                .filter(|(old, _)| old.generation == header.generation)
                .context("it was made with an old key after the passphrase had changed")?;
            (old.key()?, closed.info.clone())
        };
        let device_name = self
            .body
            .devices
            .iter()
            .find(|d| d.id == info.device)
            .map_or(String::new(), |d| d.name.clone());
        let snapshot = Snapshot {
            id: id.into(),
            device_name,
            info,
        };
        Ok((file, key, snapshot))
    }

    fn closed(&self, id: &str) -> Option<(&Old, &Closed)> {
        self.body
            .old
            .iter()
            .flat_map(|o| o.snapshots.iter().map(move |s| (o, s)))
            .find(|(_, s)| s.id == id)
    }

    /// `seen` are snapshots this computer knows to have existed.
    fn history(&self, seen: &BTreeSet<String>) -> Result<History> {
        let mut history = History::default();
        let list =
            fs::read_dir(&self.dir).with_context(|| format!("reading {}", self.dir.display()))?;
        for item in list {
            let name = item?.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(END)) else {
                continue;
            };
            if self.is_deleted(id) {
                continue;
            }
            match self.find(id) {
                Ok((_, _, snapshot)) => history.snapshots.push(snapshot),
                // Deleted by another program after the folder was listed.
                Err(_) if crypt::is_id(id) && !self.path(id).exists() => {}
                Err(e) => history.refused.push((id.into(), format!("{e:#}"))),
            }
        }
        history.snapshots.sort_by(|a, b| {
            (b.info.time, b.info.number, &b.id).cmp(&(a.info.time, a.info.number, &a.id))
        });
        history.refused.sort();
        let present: BTreeSet<&String> = history.snapshots.iter().map(|s| &s.id).collect();
        let parents = history.snapshots.iter().flat_map(|s| &s.info.parents);
        let closed = self
            .body
            .old
            .iter()
            .flat_map(|o| &o.snapshots)
            .map(|s| &s.id);
        let expected: BTreeSet<&String> = seen.iter().chain(parents).chain(closed).collect();
        history.missing = expected
            .into_iter()
            .filter(|id| !present.contains(id) && !self.is_deleted(id))
            .cloned()
            .collect();
        history.newest = self.newest(&history.snapshots);
        Ok(history)
    }

    /// Snapshots that no other one continues, looking through deleted ones.
    fn newest(&self, all: &[Snapshot]) -> Vec<String> {
        let mut parents: BTreeMap<&str, &[String]> = BTreeMap::new();
        for d in &self.body.deleted {
            parents.insert(&d.id, &d.parents);
        }
        for s in all {
            parents.insert(&s.id, &s.info.parents);
        }
        let mut covered = BTreeSet::new();
        let mut next: Vec<&String> = all.iter().flat_map(|s| &s.info.parents).collect();
        while let Some(id) = next.pop() {
            if covered.insert(id) {
                next.extend(parents.get(id.as_str()).copied().unwrap_or_default());
            }
        }
        all.iter()
            .map(|s| s.id.clone())
            .filter(|id| !covered.contains(id))
            .collect()
    }

    fn check(&self, id: &str) -> Result<(file::Snapshot, Key, Snapshot)> {
        let (mut file, key, snapshot) = self.find(id)?;
        if let Some((_, closed)) = self.closed(id) {
            ensure!(
                file.sha256()? == closed.sha256,
                "the snapshot was changed after the passphrase had changed"
            );
        }
        file.read(&key, |_| Ok(None))?;
        Ok((file, key, snapshot))
    }

    fn restore(&self, id: &str, to: &Path) -> Result<Restored> {
        // Another one would take the unfinished folder of this one for left over.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        ensure!(
            to.symlink_metadata().is_err(),
            "{} already exists; choose a new folder, so that nothing is overwritten",
            to.display()
        );
        let name = to
            .file_name()
            .and_then(|n| n.to_str())
            .context("give the new folder a name")?;
        let parent = match to.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let parent = fs::canonicalize(parent)
            .with_context(|| format!("the folder {} was not found", parent.display()))?;
        ensure!(
            !fs::canonicalize(&self.dir).is_ok_and(|d| parent.starts_with(d)),
            "choose a folder outside of the backup"
        );
        // Everything is checked once before the first byte is written.
        let (mut file, key, snapshot) = self.check(id)?;
        let start = format!(".{name}.restoring-");
        erase_leftovers(&parent, &start)?;
        let staging = Staging(parent.join(format!("{start}{}", crypt::new_id()?)));
        private_folder(&staging.0)?;
        let files = file.read(&key, |entry| {
            let mut path = staging.0.clone();
            let mut parts = entry.path.split('/').peekable();
            while let Some(part) = parts.next() {
                path.push(part);
                if parts.peek().is_some() && !path.is_dir() {
                    private_folder(&path)?;
                }
            }
            Ok(Some(private_file(&path)?))
        })?;
        let db = database(&staging.0)?;
        db.execute(
            "INSERT INTO base VALUES (?1, ?2)",
            [id, self.ring.vault.as_str()],
        )?;
        drop(db);
        sync(&staging.0)?;
        let to = parent.join(name);
        // Taking the name first makes sure that nothing else is there. Renaming
        // then replaces this empty folder, and fails if it is no longer empty.
        #[cfg(unix)]
        private_folder(&to)?;
        if let Err(e) = fs::rename(&staging.0, &to) {
            #[cfg(unix)]
            let _ = fs::remove_dir(&to);
            return Err(e).with_context(|| format!("naming the folder {}", to.display()));
        }
        sync(&parent)?;
        Ok(Restored {
            snapshot,
            folder: to,
            files,
        })
    }
}

/// A half restored folder, erased if it is not finished.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What a restore that was killed left behind is readable, so it must go.
fn erase_leftovers(parent: &Path, start: &str) -> Result<()> {
    for item in fs::read_dir(parent)? {
        let item = item?;
        let name = item.file_name();
        let end = name.to_str().and_then(|n| n.strip_prefix(start));
        if end.is_some_and(crypt::is_id) && item.file_type()?.is_dir() {
            fs::remove_dir_all(item.path())?;
        }
    }
    Ok(())
}

fn private_folder(path: &Path) -> Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut new = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut new, 0o700);
    new.create(path)
        .with_context(|| format!("creating {}", path.display()))
}

fn private_file(path: &Path) -> Result<File> {
    let mut new = fs::OpenOptions::new();
    new.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);
    new.open(path)
        .with_context(|| format!("creating {}", path.display()))
}

fn remove_if_there(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("deleting {}", path.display()))
        }
        _ => Ok(()),
    }
}

impl Vault {
    pub fn is_set_up(home: &Path) -> Result<bool> {
        Ok(home.join("vault.db").exists() && here(&database(home)?)?.is_some())
    }

    pub fn open(home: &Path) -> Result<Self> {
        ensure!(
            Self::is_set_up(home)?,
            "no backup is set up on this computer"
        );
        Ok(Self {
            home: home.into(),
            db: database(home)?,
        })
    }

    fn here(&self) -> Result<Here> {
        here(&self.db)?.context("no backup is set up on this computer")
    }

    pub fn folder(&self) -> Result<PathBuf> {
        Ok(self.here()?.folder.into())
    }

    /// The id of this computer in the list of devices.
    pub fn device(&self) -> Result<String> {
        Ok(self.here()?.device)
    }

    /// Open the folder, if this computer may and the folder is not outdated.
    fn opened(&self) -> Result<Opened> {
        let here = self.here()?;
        let dir = Path::new(&here.folder).join(FOLDER);
        let ring = Ring::load(&dir)?;
        ensure!(
            ring.vault == here.vault,
            "another backup is in this folder now; nothing was done"
        );
        check_age(&here, &ring)?;
        ensure!(
            ring.generation == here.generation,
            "this computer was removed from the backup, or the passphrase changed; \
             to join again, enter the new passphrase"
        );
        let body = ring.body(&here.key)?;
        ensure!(
            body.devices
                .iter()
                .any(|d| d.id == here.device && d.removed.is_none()),
            "this computer is not on the list of the backup; to join again, enter the passphrase"
        );
        self.note_revision(&ring)?;
        Ok(Opened {
            dir,
            ring,
            body,
            key: here.key,
        })
    }

    /// From now on an older key file is refused.
    fn note_revision(&self, ring: &Ring) -> Result<()> {
        self.db.execute(
            "UPDATE here SET revision = MAX(revision, ?1) WHERE generation = ?2",
            params![ring.revision, ring.generation],
        )?;
        Ok(())
    }

    fn lock(&self) -> Result<File> {
        let dir = self.folder()?.join(FOLDER);
        ensure!(
            dir.is_dir(),
            "the backup folder {} was not found; check that the disk or folder is connected",
            dir.display()
        );
        lock(&dir)
    }

    fn history_of(&self, opened: &Opened) -> Result<History> {
        let mut q = self.db.prepare("SELECT id FROM seen")?;
        let seen = q
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let history = opened.history(&seen)?;
        let tx = self.db.unchecked_transaction()?;
        for s in &history.snapshots {
            tx.execute(
                "INSERT OR IGNORE INTO seen VALUES (?1, ?2, ?3)",
                params![s.id, s.info.device, s.info.number],
            )?;
        }
        tx.commit()?;
        Ok(history)
    }

    pub fn history(&self) -> Result<History> {
        self.history_of(&self.opened()?)
    }

    fn base(&self) -> Result<BTreeSet<String>> {
        let mut q = self.db.prepare("SELECT id FROM base")?;
        let all = q.query_map([], |r| r.get(0))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    /// Back up everything as it is now. If nothing changed since the last
    /// snapshot of this computer, that one is returned.
    pub fn snapshot(&mut self, now: i64) -> Result<Snapshot> {
        let _lock = self.lock()?;
        let opened = self.opened()?;
        let device = self.device()?;
        let history = self.history_of(&opened)?;
        let last = history
            .snapshots
            .iter()
            .filter(|s| s.info.device == device)
            .max_by_key(|s| s.info.number);
        let mut parents = self.base()?;
        // Differs from the base only if the program stopped before noting it.
        parents.extend(last.map(|s| s.id.clone()));

        let collected = home::collect(&self.home)?;
        let content = file::content(&collected)?;
        if let Some(last) = last
            && last.info.content == content
            && parents.len() == 1
            && opened.check(&last.id).is_ok()
        {
            return Ok(last.clone());
        }
        let known: i64 = self.db.query_row(
            "SELECT COALESCE(MAX(number), 0) FROM seen WHERE device = ?1",
            [&device],
            |r| r.get(0),
        )?;
        let info = Info {
            number: known + 1,
            time: now,
            files: collected.files.len(),
            bytes: collected.files.iter().map(|(e, _)| e.size).sum(),
            content,
            models: collected.models.clone(),
            skipped: collected.skipped.clone(),
            parents: parents.into_iter().collect(),
            device: device.clone(),
        };
        let id = crypt::new_id()?;
        let partial = opened.dir.join(format!("{device}.partial"));
        remove_if_there(&partial)?;
        let written = File::create_new(&partial)
            .context("creating the snapshot")
            .and_then(|out| {
                let ring = &opened.ring;
                let names = (ring.vault.as_str(), id.as_str(), ring.generation);
                file::write(out, names, &opened.key, &info, &collected)?;
                // A backup that was never read back may not be one.
                file::Snapshot::open(File::open(&partial)?)?.read(&opened.key, |_| Ok(None))?;
                Ok(fs::rename(&partial, opened.path(&id))?)
            });
        if let Err(e) = written {
            let _ = fs::remove_file(&partial);
            return Err(e.context("the snapshot was not made"));
        }
        sync(&opened.dir)?;
        self.note_made(&id, &opened.ring.vault, &info)?;
        Ok(opened.find(&id)?.2)
    }

    fn note_made(&mut self, id: &str, vault: &str, info: &Info) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO seen VALUES (?1, ?2, ?3)",
            params![id, info.device, info.number],
        )?;
        tx.execute("DELETE FROM base", [])?;
        tx.execute("INSERT INTO base VALUES (?1, ?2)", [id, vault])?;
        tx.commit()?;
        Ok(())
    }

    /// Decrypt and check a whole snapshot without writing anything.
    pub fn check(&self, id: &str) -> Result<Snapshot> {
        Ok(self.opened()?.check(id)?.2)
    }

    /// Restore a snapshot into `to`, which must not exist. If snapshots that
    /// were seen before are missing, this is refused unless `accept_older`.
    pub fn restore(&self, id: &str, to: &Path, accept_older: bool) -> Result<Restored> {
        let opened = self.opened()?;
        let missing = self.history_of(&opened)?.missing.len();
        ensure!(
            missing == 0 || accept_older,
            "{missing} snapshots that existed before are missing, so the folder may be an older copy; \
             wait until it has finished syncing, or allow restoring from it anyway"
        );
        opened.restore(id, to)
    }

    /// Say that the data here now has everything wanted from `id`, a version
    /// made elsewhere at the same time. The next snapshot continues both.
    pub fn settle(&mut self, id: &str) -> Result<()> {
        let opened = self.opened()?;
        ensure!(
            self.history_of(&opened)?.newest.iter().any(|n| n == id),
            "only one of the newest versions can be settled"
        );
        self.db.execute(
            "INSERT OR IGNORE INTO base VALUES (?1, ?2)",
            [id, opened.ring.vault.as_str()],
        )?;
        Ok(())
    }

    /// Delete one snapshot for good. Copies made by others are not reached.
    pub fn delete(&mut self, id: &str) -> Result<()> {
        ensure!(crypt::is_id(id), "{id:?} is not the id of a snapshot");
        let _lock = self.lock()?;
        let opened = self.opened()?;
        if !opened.is_deleted(id) {
            let history = self.history_of(&opened)?;
            let found = history.snapshots.iter().find(|s| s.id == id);
            ensure!(
                found.is_some()
                    || history.missing.iter().any(|m| m == id)
                    || history.refused.iter().any(|(r, _)| r == id),
                "there is no such snapshot"
            );
            let mut body = opened.body.clone();
            body.deleted.push(Deleted {
                id: id.into(),
                parents: found.map_or(Vec::new(), |s| s.info.parents.clone()),
            });
            for old in &mut body.old {
                old.snapshots.retain(|s| s.id != id);
            }
            body.old.retain(|o| !o.snapshots.is_empty());
            let next = opened.ring.next(&opened.key, &body)?;
            next.save(&opened.dir)?;
            self.note_revision(&next)?;
        }
        remove_if_there(&opened.path(id))
    }

    /// Every device that ever joined, removed ones included.
    pub fn devices(&self) -> Result<Vec<Device>> {
        Ok(self.opened()?.body.devices)
    }

    /// Remove a computer. Because it may know the passphrase, a new one is
    /// needed. Returns the new recovery code; see [`REMOVAL_NOTE`].
    pub fn remove_device(
        &mut self,
        secret: &Secret,
        device: &str,
        new_passphrase: &str,
        now: i64,
    ) -> Result<Zeroizing<String>> {
        ensure!(
            device != self.device()?,
            "this is the computer you are using; to stop its backup, leave the backup instead"
        );
        self.change(secret, new_passphrase, |body| {
            let found = body
                .devices
                .iter_mut()
                .find(|d| d.id == device && d.removed.is_none())
                .context("this computer is not on the list, or was already removed")?;
            found.removed = Some(now);
            Ok(())
        })
    }

    /// Returns the new recovery code; the old one stops working. The other
    /// computers must enter the new passphrase once.
    pub fn change_passphrase(
        &mut self,
        secret: &Secret,
        new_passphrase: &str,
    ) -> Result<Zeroizing<String>> {
        self.change(secret, new_passphrase, |_| Ok(()))
    }

    fn change(
        &mut self,
        secret: &Secret,
        new_passphrase: &str,
        edit: impl FnOnce(&mut Body) -> Result<()>,
    ) -> Result<Zeroizing<String>> {
        crypt::check_passphrase(new_passphrase)?;
        let _lock = self.lock()?;
        let opened = self.opened()?;
        opened.ring.unlock(secret)?;
        ensure!(
            opened
                .ring
                .unlock(&Secret::Passphrase(new_passphrase))
                .is_err(),
            "the new passphrase must be different from the present one"
        );
        let mut body = opened.body.clone();
        edit(&mut body)?;
        let history = self.history_of(&opened)?;
        ensure!(
            history.missing.is_empty(),
            "{} snapshots are missing and could not be opened after this change; \
             wait until the folder has finished syncing, or delete them from the list first",
            history.missing.len()
        );
        let mut closed = Vec::new();
        for s in history.snapshots {
            if opened.closed(&s.id).is_none() {
                closed.push(Closed {
                    sha256: opened.find(&s.id)?.0.sha256()?,
                    id: s.id,
                    info: s.info,
                });
            }
        }
        if !closed.is_empty() {
            let old = Old::new(opened.ring.generation, &opened.key, closed);
            body.old.push(old);
        }
        let next = (opened.ring.generation + 1, opened.ring.revision + 1);
        let vault = opened.ring.vault.clone();
        let (ring, key, code) = Ring::new(vault, next, new_passphrase, rounds(), &body)?;
        ring.save(&opened.dir)?;
        let (folder, device) = (self.folder()?, self.device()?);
        save_here(&mut self.db, &folder, &device, &ring, &key)?;
        Ok(code)
    }

    /// Make a snapshot by itself every so many hours, or no longer.
    pub fn set_timer(&self, hours: Option<u32>, now: i64) -> Result<()> {
        let Some(hours) = hours else {
            self.db.execute("DELETE FROM timer", [])?;
            return Ok(());
        };
        ensure!(
            (1..=MOST_HOURS).contains(&hours),
            "choose 1 to {MOST_HOURS} hours"
        );
        self.db.execute(
            "INSERT OR REPLACE INTO timer VALUES (1, ?1, ?2, NULL)",
            params![hours, now],
        )?;
        Ok(())
    }

    pub fn timer(&self) -> Result<Option<Timer>> {
        let t = self
            .db
            .query_row("SELECT hours, next, error FROM timer", [], |r| {
                Ok(Timer {
                    hours: r.get(0)?,
                    next: r.get(1)?,
                    error: r.get(2)?,
                })
            })
            .optional()?;
        Ok(t)
    }

    /// Make a snapshot if it is time. After a failure it is tried again every
    /// hour. Returns the reason of a failure once, not again while it lasts.
    pub fn tick(&mut self, now: i64) -> Result<Option<String>> {
        // One program takes the turn, also if several run. A time far ahead
        // comes from a clock that was wrong.
        let mine = self.db.execute(
            "UPDATE timer SET next = ?1 + 3600
             WHERE next <= ?1 OR next > ?1 + hours * 3600 + 3600",
            [now],
        )?;
        let Some(timer) = self.timer()?.filter(|_| mine == 1) else {
            return Ok(None);
        };
        match self.snapshot(now) {
            Ok(_) => {
                self.db.execute(
                    "UPDATE timer SET next = ?1 + hours * 3600, error = NULL",
                    [now],
                )?;
                Ok(None)
            }
            Err(e) => {
                let why = format!("{e:#}");
                self.db.execute("UPDATE timer SET error = ?1", [&why])?;
                Ok(timer.error.is_none().then_some(why))
            }
        }
    }

    /// Stop backing up this computer. The snapshots stay in the folder.
    pub fn leave(self) -> Result<()> {
        self.db.execute_batch(
            "BEGIN IMMEDIATE; DELETE FROM here; DELETE FROM seen; DELETE FROM base; DELETE FROM timer; COMMIT;",
        )?;
        Ok(())
    }
}

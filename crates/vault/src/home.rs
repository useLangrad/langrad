//! What of the Langrad folder goes into a snapshot, and under which names.

use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, MAIN_DB, OpenFlags, backup::StepResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};
use zeroize::Zeroizing;

/// Memory and chats, corrections, workers, and the watched addresses. What is
/// not here stays on this computer: the record of activity, money and keys,
/// and automations, which would otherwise run on two computers.
const DATABASES: [&str; 4] = ["chats.db", "corrections.db", "workers.db", "watch.db"];
/// `chats.key` opens the chats; like all in a snapshot it is encrypted there.
/// `skill-chats.json` says which skills are on in which chat.
const SETTINGS: [&str; 3] = ["language", "chats.key", "skill-chats.json"];
/// A skill is its text and Langrad's record of it; nothing else is kept of one.
const OF_A_SKILL: [&str; 2] = ["SKILL.md", "langrad.json"];
/// Databases are copied in memory, so that no readable copy is left on a disk.
const BIGGEST_DATABASES: u64 = 512 << 20;
const BIGGEST_SMALL_FILE: u64 = 1 << 20;
pub const MOST_FILES: usize = 10_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// A model that the backed up workers need. Its files are not in the backup.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Model {
    pub name: String,
    pub source: String,
    pub revision: String,
    pub files: Vec<Entry>,
}

pub enum Bytes {
    Memory(Zeroizing<Vec<u8>>),
    File(PathBuf),
}

#[derive(Default)]
pub struct Collected {
    pub files: Vec<(Entry, Bytes)>,
    pub models: Vec<Model>,
    /// Versions whose file is missing or damaged, so not in the backup
    pub skipped: Vec<String>,
}

fn is_worker(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A name in the open format of skills: a-z, 0-9 and single hyphens
fn is_skill(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// The skills a person made or added. A folder that is no skill, a link and
/// whatever else lies there are left out.
fn collect_skills(home: &Path, all: &mut Collected) -> Result<()> {
    let Ok(folders) = fs::read_dir(home.join("skills")) else {
        return Ok(());
    };
    let mut names: Vec<String> = folders
        .filter_map(|f| f.ok()?.file_name().into_string().ok())
        .filter(|name| is_skill(name))
        .collect();
    names.sort();
    for name in names {
        let folder = home.join("skills").join(&name);
        let real = fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir());
        let whole = |file: &&str| {
            fs::symlink_metadata(folder.join(file))
                .is_ok_and(|m| m.is_file() && m.len() <= BIGGEST_SMALL_FILE)
        };
        if !real || !OF_A_SKILL.iter().all(whole) {
            all.skipped.push(format!("skills/{name}"));
            continue;
        }
        for file in OF_A_SKILL {
            let bytes = small(&folder.join(file))?;
            all.files
                .push(entry(format!("skills/{name}/{file}"), bytes));
        }
    }
    Ok(())
}

fn is_number(s: &str) -> bool {
    !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<i64>().is_ok()
}

/// Only names this module gives out, so no path can lead out of a folder.
pub fn is_allowed(path: &str) -> bool {
    match *path.split('/').collect::<Vec<_>>() {
        [name] => DATABASES.contains(&name) || SETTINGS.contains(&name),
        ["skills", skill, file] => is_skill(skill) && OF_A_SKILL.contains(&file),
        ["workers", worker, file] => {
            is_worker(worker) && file.strip_suffix(".safetensors").is_some_and(is_number)
        }
        ["workers", worker, "reports", file] => {
            is_worker(worker) && file.strip_suffix(".json").is_some_and(is_number)
        }
        _ => false,
    }
}

pub fn digest(mut from: impl Read) -> io::Result<(u64, String)> {
    let mut hash = Sha256::new();
    let size = io::copy(&mut from, &mut hash)?;
    Ok((size, format!("{:x}", hash.finalize())))
}

/// Its size, if it is an ordinary file. Links are not followed.
fn size(path: &Path) -> Result<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(Some(m.len())),
        Ok(_) => bail!(
            "{} is a link or a folder, not a file; it cannot be backed up",
            path.display()
        ),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// One consistent moment of a database that others may be writing to.
fn copy_database(path: &Path) -> Result<Connection> {
    // It must be writable to finish what a stopped program left half done.
    let from = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    from.busy_timeout(Duration::from_secs(10))?;
    let mut to = Connection::open_in_memory()?;
    let step = rusqlite::backup::Backup::new(&from, &mut to)?.step(-1)?;
    ensure!(
        step == StepResult::Done,
        "it is busy; try again in a moment"
    );
    let state: String = to.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    ensure!(state == "ok", "it is damaged: {state}");
    Ok(to)
}

fn entry(path: String, bytes: Vec<u8>) -> (Entry, Bytes) {
    let entry = Entry {
        path,
        size: bytes.len() as u64,
        sha256: format!("{:x}", Sha256::digest(&bytes)),
    };
    (entry, Bytes::Memory(Zeroizing::new(bytes)))
}

fn small(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(BIGGEST_SMALL_FILE + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= BIGGEST_SMALL_FILE,
        "{} is too big",
        path.display()
    );
    Ok(bytes)
}

pub fn collect(home: &Path) -> Result<Collected> {
    let mut all = Collected::default();
    let mut total = 0;
    let mut models = BTreeSet::new();
    for name in DATABASES {
        let path = home.join(name);
        let Some(size) = size(&path)? else { continue };
        total += size;
        ensure!(
            total <= BIGGEST_DATABASES,
            "chats, corrections and workers together are over {} MB, more than a backup can hold",
            BIGGEST_DATABASES >> 20
        );
        let db = copy_database(&path).with_context(|| format!("copying {}", path.display()))?;
        if name == "workers.db" {
            collect_workers(home, &db, &mut all, &mut models)?;
        }
        all.files
            .push(entry(name.into(), db.serialize(MAIN_DB)?.to_vec()));
    }
    for name in SETTINGS {
        let path = home.join(name);
        if size(&path)?.is_some() {
            all.files.push(entry(name.into(), small(&path)?));
        }
    }
    collect_skills(home, &mut all)?;
    ensure!(
        !all.files.is_empty(),
        "there is nothing to back up in {}",
        home.display()
    );
    ensure!(
        all.files.len() <= MOST_FILES,
        "there are over {MOST_FILES} files to back up; reject old versions first"
    );
    all.models = models.into_iter().map(|m| model(home, m)).collect();
    Ok(all)
}

fn collect_workers(
    home: &Path,
    db: &Connection,
    all: &mut Collected,
    models: &mut BTreeSet<String>,
) -> Result<()> {
    let mut q = db.prepare("SELECT name, model FROM workers ORDER BY name")?;
    let workers: Vec<(String, String)> = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut q = db.prepare(
        "SELECT number, sha256 FROM versions WHERE worker = ?1 AND rejected = 0 ORDER BY number",
    )?;
    for (worker, model) in workers {
        ensure!(
            is_worker(&worker),
            "the worker name {worker:?} is not allowed"
        );
        models.insert(model);
        let versions: Vec<(i64, String)> = q
            .query_map([&worker], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (number, sha256) in versions {
            let name = format!("workers/{worker}/{number}.safetensors");
            let path = home.join(&name);
            let found = match size(&path)? {
                Some(_) => Some(digest(File::open(&path)?)?),
                None => None,
            };
            match found {
                Some((size, found)) if found == sha256 => all.files.push((
                    Entry {
                        path: name,
                        size,
                        sha256,
                    },
                    Bytes::File(path),
                )),
                _ => all.skipped.push(name),
            }
            let name = format!("workers/{worker}/reports/{number}.json");
            let path = home.join(&name);
            if size(&path)?.is_some() {
                all.files.push(entry(name, small(&path)?));
            }
        }
    }
    Ok(())
}

/// What is known about a model here. Without its manifest, only the name.
fn model(home: &Path, name: String) -> Model {
    #[derive(Deserialize)]
    struct Manifest {
        source: String,
        revision: String,
        files: Vec<Entry>,
    }
    let plain = !name.starts_with('.') && !name.contains(['/', '\\']);
    let manifest = plain
        .then(|| small(&home.join("models").join(&name).join("manifest.json")).ok())
        .flatten()
        .and_then(|raw| serde_json::from_slice::<Manifest>(&raw).ok());
    match manifest {
        Some(m) => Model {
            name,
            source: m.source,
            revision: m.revision,
            files: m.files,
        },
        None => Model {
            name,
            source: String::new(),
            revision: String::new(),
            files: Vec::new(),
        },
    }
}

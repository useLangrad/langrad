//! What items hold, wherever it is stored.

use crate::items::TaskState;
use anyhow::{Context, Result, bail, ensure};
use code::change::{Changes, FileEdit, Repair, State};
use learn::{
    Correction, Corrections,
    chats::{Chats, Note},
    remove_secrets,
    versions::Workers,
};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    cell::OnceCell,
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

/// Largest file, chat or other single item
pub const FILE_LIMIT: u64 = 16 << 20;
/// Largest trained add-on in an archive
pub(crate) const ADDON_LIMIT: u64 = 256 << 20;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Chat,
    Note,
    Worker,
    Version,
    Correction,
    Change,
    File,
    Task,
}

impl Kind {
    pub const ALL: [Self; 8] = [
        Self::Chat,
        Self::Note,
        Self::Worker,
        Self::Version,
        Self::Correction,
        Self::Change,
        Self::File,
        Self::Task,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Note => "note",
            Self::Worker => "worker",
            Self::Version => "version",
            Self::Correction => "correction",
            Self::Change => "change",
            Self::File => "file",
            Self::Task => "task",
        }
    }
}

impl std::str::FromStr for Kind {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|k| k.name() == s)
            .context("choose chat, note, worker, version, correction, change, file or task")
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Said {
    pub question: String,
    pub answer: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChatData {
    pub worker: String,
    pub created: i64,
    pub exchanges: Vec<Said>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NoteData {
    pub worker: String,
    pub text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerData {
    name: String,
    model: String,
    /// Version in use; 0 is the untrained model
    using: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VersionData {
    pub worker: String,
    pub model: String,
    pub number: i64,
    pub created: i64,
    pub sha256: String,
    pub note: String,
    pub rejected: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorrectionData {
    created: i64,
    status: String,
    may_train: bool,
    model: String,
    language: String,
    family: String,
    prompt: String,
    wrong: String,
    right: String,
    why: String,
    source: String,
    command: String,
}

/// Without the folder it was made in: that is a place on one computer.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeData {
    goal: String,
    worker: String,
    files: Vec<FileEdit>,
    repairs: Vec<Repair>,
    fixed: Vec<String>,
    remaining: Vec<String>,
    state: State,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskData {
    pub title: String,
    pub detail: String,
    pub state: TaskState,
    pub worker: String,
    pub created: i64,
    pub changed: i64,
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether bytes from an archive are a complete item of this kind.
pub(crate) fn check(kind: Kind, bytes: &[u8]) -> Result<()> {
    fn is<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
        Ok(serde_json::from_slice(bytes)?)
    }
    match kind {
        Kind::Chat => ensure!(!is::<ChatData>(bytes)?.exchanges.is_empty(), "empty chat"),
        Kind::Note => {
            let text = is::<NoteData>(bytes)?.text;
            ensure!(
                !text.trim().is_empty() && text.chars().count() <= 500,
                "a note has 1 to 500 characters"
            );
        }
        Kind::Worker => drop(is::<WorkerData>(bytes)?),
        Kind::Version => drop(is::<VersionData>(bytes)?),
        Kind::Correction => drop(is::<CorrectionData>(bytes)?),
        Kind::Change => drop(is::<ChangeData>(bytes)?),
        Kind::Task => drop(is::<TaskData>(bytes)?),
        Kind::File => {}
    }
    Ok(())
}

fn scrub_value(v: &mut Value) -> usize {
    match v {
        Value::String(s) => {
            let (clean, n) = remove_secrets(s);
            if n > 0 {
                *s = clean;
            }
            n
        }
        Value::Array(all) => all.iter_mut().map(scrub_value).sum(),
        Value::Object(all) => all.values_mut().map(scrub_value).sum(),
        _ => 0,
    }
}

/// Remove what looks like passwords and keys. Untouched content keeps its
/// exact bytes, and the order of fields never depends on how the app was built.
pub(crate) fn scrub(kind: Kind, bytes: Vec<u8>) -> Result<(Vec<u8>, usize)> {
    fn back<T: Serialize + DeserializeOwned>(v: Value) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&serde_json::from_value::<T>(v)?)?)
    }
    let mut v: Value = serde_json::from_slice(&bytes)?;
    let n = scrub_value(&mut v);
    if n == 0 {
        return Ok((bytes, 0));
    }
    let clean = match kind {
        Kind::Chat => back::<ChatData>(v),
        Kind::Note => back::<NoteData>(v),
        Kind::Worker => back::<WorkerData>(v),
        Kind::Version => back::<VersionData>(v),
        Kind::Correction => back::<CorrectionData>(v),
        Kind::Change => back::<ChangeData>(v),
        Kind::Task => back::<TaskData>(v),
        Kind::File => bail!("files are never rewritten"),
    }?;
    Ok((clean, n))
}

/// Files that usually hold passwords or keys.
pub fn looks_secret(path: &str) -> bool {
    let starts = [".env", "id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"];
    let ends = [
        ".env",
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".jks",
        ".keystore",
        ".kdbx",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".pgpass",
    ];
    path.to_lowercase().split('/').any(|n| {
        [".ssh", ".gnupg", ".aws"].contains(&n)
            || n.contains("credential")
            || starts.iter().any(|s| n.starts_with(s))
            || ends.iter().any(|e| n.ends_with(e))
    })
}

/// A name that stays inside its folder on every system.
pub fn check_path(path: &str) -> Result<()> {
    let good = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part.len() <= 255
            && !part.contains(|c: char| c.is_control() || c == '\\' || c == ':')
    };
    ensure!(
        path.len() <= 1024 && path.split('/').all(good),
        "{:?} is not a safe file name; use a short relative path without .. and without \\ or :",
        path.chars().take(80).collect::<String>()
    );
    Ok(())
}

/// Read a normal file, refusing links at its end and more than the limit.
pub(crate) fn read_limited(path: &Path, most: u64) -> Result<Option<Vec<u8>>> {
    let about = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        r => r.with_context(|| format!("opening {}", path.display()))?,
    };
    ensure!(
        about.is_file(),
        "{} is a link or not a normal file",
        path.display()
    );
    let mut options = fs::OpenOptions::new();
    options.read(true);
    // From fcntl.h of macOS: no links anywhere in the path, and no waiting for
    // the other end of a pipe.
    #[cfg(target_os = "macos")]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, 0x2000_0000 | 0x4);
    let file = options
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    // Something else may have been put there since the first look.
    let opened = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            (opened.dev(), opened.ino()) == (about.dev(), about.ino()),
            "{} was replaced while it was opened; try again",
            path.display()
        );
    }
    let mut bytes = Vec::new();
    if opened.len() <= most {
        file.take(most + 1).read_to_end(&mut bytes)?;
    }
    ensure!(
        opened.len() <= most && bytes.len() as u64 <= most,
        "{} is larger than {} MB",
        path.display(),
        most >> 20
    );
    Ok(Some(bytes))
}

/// Go from an allowed folder through folders inside it. No part of the way
/// may be a link. `None` if a part does not exist.
fn walk(folder: &Path, parts: &[&str], inner: &str) -> Result<Option<PathBuf>> {
    let mut path = folder.to_path_buf();
    match folder.canonicalize() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        r => ensure!(r? == folder, "the folder was replaced by a link"),
    }
    for part in parts {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            r => ensure!(r?.is_dir(), "{inner} leads through a link"),
        }
    }
    Ok(Some(path))
}

/// Read a file of an allowed folder. No part of the way there may be a link.
pub(crate) fn read_in_folder(folder: &Path, inner: &str) -> Result<Option<Vec<u8>>> {
    read_in_folder_limited(folder, inner, FILE_LIMIT)
}

/// The same, with the caller's own limit for the size of the file.
pub fn read_in_folder_limited(folder: &Path, inner: &str, most: u64) -> Result<Option<Vec<u8>>> {
    check_path(inner)?;
    let parts: Vec<&str> = inner.split('/').collect();
    let Some(mut path) = walk(folder, &parts[..parts.len() - 1], inner)? else {
        return Ok(None);
    };
    path.push(parts[parts.len() - 1]);
    let bytes = read_limited(&path, most)?;
    ensure!(
        bytes.is_none() || path.canonicalize()?.starts_with(folder),
        "{inner} is outside the folder"
    );
    Ok(bytes)
}

/// A folder inside an allowed folder, or that folder itself for an empty
/// name. No part of the way there may be a link.
pub fn folder_in_folder(folder: &Path, inner: &str) -> Result<Option<PathBuf>> {
    let parts: Vec<&str> = if inner.is_empty() {
        Vec::new()
    } else {
        check_path(inner)?;
        inner.split('/').collect()
    };
    let Some(path) = walk(folder, &parts, inner)? else {
        return Ok(None);
    };
    ensure!(
        path.canonicalize()?.starts_with(folder),
        "{inner} is outside the folder"
    );
    Ok(Some(path))
}

/// One row of `items`.
pub(crate) struct Entry {
    pub id: String,
    pub project: String,
    pub kind: Kind,
    pub reference: Option<String>,
    pub folder: Option<PathBuf>,
    pub name: String,
    pub rights: String,
    pub added: i64,
}

pub(crate) const ENTRY: &str =
    "SELECT i.id, i.project, i.kind, i.reference, f.path, i.name, i.rights, i.added
     FROM items i LEFT JOIN folders f ON f.id = i.folder";

pub(crate) fn read_entry(r: &Row) -> rusqlite::Result<Entry> {
    let kind: String = r.get(2)?;
    Ok(Entry {
        id: r.get(0)?,
        project: r.get(1)?,
        kind: kind
            .parse()
            .map_err(|_| rusqlite::Error::InvalidColumnName(kind))?,
        reference: r.get(3)?,
        folder: r.get::<_, Option<String>>(4)?.map(PathBuf::from),
        name: r.get(5)?,
        rights: r.get(6)?,
        added: r.get(7)?,
    })
}

pub(crate) fn entries(db: &Connection, project: &str) -> Result<Vec<Entry>> {
    let mut q = db.prepare(&format!("{ENTRY} WHERE i.project = ?1 ORDER BY i.seq"))?;
    let all = q.query_map([project], read_entry)?;
    Ok(all.collect::<rusqlite::Result<_>>()?)
}

/// Everything an item can come from. Each store is opened when first needed.
pub(crate) struct Sources<'a> {
    db: &'a Connection,
    home: &'a Path,
    /// With the time each chat began
    chats: OnceCell<(Chats, HashMap<i64, i64>)>,
    notes: OnceCell<Vec<Note>>,
    corrections: OnceCell<HashMap<i64, Correction>>,
    workers: OnceCell<Workers>,
}

fn once<T>(cell: &OnceCell<T>, make: impl FnOnce() -> Result<T>) -> Result<&T> {
    if cell.get().is_none() {
        let _ = cell.set(make()?);
    }
    cell.get().context("a store could not be opened")
}

/// `dev:3` is version 3 of the worker dev.
fn version_parts(reference: &str) -> Result<(&str, i64)> {
    reference
        .rsplit_once(':')
        .and_then(|(w, n)| Some((w, n.parse().ok().filter(|n| *n > 0)?)))
        .context("write a version as WORKER:NUMBER, such as dev:3")
}

/// The one way to write a reference, so that nothing is linked twice.
pub(crate) fn tidy(kind: Kind, reference: &str) -> Result<String> {
    match kind {
        Kind::Worker => Ok(reference.to_string()),
        Kind::Version => {
            let (worker, number) = version_parts(reference)?;
            Ok(format!("{worker}:{number}"))
        }
        Kind::Chat | Kind::Note | Kind::Correction | Kind::Change => reference
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .map(|n| n.to_string())
            .with_context(|| format!("give the number of the {}", kind.name())),
        Kind::File | Kind::Task => bail!("a {} is added, not linked", kind.name()),
    }
}

impl<'a> Sources<'a> {
    pub fn new(db: &'a Connection, home: &'a Path) -> Self {
        Self {
            db,
            home,
            chats: OnceCell::new(),
            notes: OnceCell::new(),
            corrections: OnceCell::new(),
            workers: OnceCell::new(),
        }
    }

    pub fn notes(&self) -> Result<&[Note]> {
        Ok(once(&self.notes, || Chats::open(self.home)?.notes())?)
    }

    fn workers(&self) -> Result<&Workers> {
        once(&self.workers, || Workers::open(self.home))
    }

    /// The exact bytes of an item, or `None` if the original is gone.
    pub fn main(&self, e: &Entry) -> Result<Option<Vec<u8>>> {
        match (e.kind, &e.reference) {
            (Kind::Task, _) => self.task(&e.id).map(Some),
            (Kind::File, Some(inner)) => match &e.folder {
                Some(folder) => read_in_folder(folder, inner),
                None => Ok(None),
            },
            (_, None) => self.held(&e.id, "main"),
            (kind, Some(reference)) => self.original(kind, reference),
        }
    }

    /// The trained add-on of a version: `None` if there is none any more.
    pub fn addon(&self, e: &Entry) -> Result<Option<Vec<u8>>> {
        let Some(reference) = &e.reference else {
            return self.held(&e.id, "data");
        };
        let (worker, number) = version_parts(reference)?;
        let all = self.workers()?.versions(worker)?;
        let Some(v) = all.iter().find(|v| v.number == number && !v.rejected) else {
            return Ok(None);
        };
        let path = self.home.canonicalize()?.join("workers").join(worker);
        let bytes = read_limited(&path.join(format!("{number}.safetensors")), ADDON_LIMIT)?;
        ensure!(
            bytes.as_ref().is_none_or(|b| digest(b) == v.sha256),
            "its file is damaged"
        );
        Ok(bytes)
    }

    fn held(&self, item: &str, part: &str) -> Result<Option<Vec<u8>>> {
        self.db
            .query_row(
                "SELECT unseal(bytes) FROM contents WHERE item = ?1 AND part = ?2",
                [item, part],
                |r| r.get(0),
            )
            .optional()
            .context("the stored copy is damaged")
    }

    fn task(&self, item: &str) -> Result<Vec<u8>> {
        let t = crate::items::task(self.db, item)?;
        Ok(serde_json::to_vec(&TaskData {
            title: t.title,
            detail: t.detail,
            state: t.state,
            worker: t.worker,
            created: t.created,
            changed: t.changed,
        })?)
    }

    /// Read something saved elsewhere on this computer.
    pub fn original(&self, kind: Kind, reference: &str) -> Result<Option<Vec<u8>>> {
        let number = || reference.parse::<i64>().context("a damaged reference");
        let bytes = match kind {
            Kind::Chat => {
                let (chats, began) = once(&self.chats, || {
                    let chats = Chats::open(self.home)?;
                    let began = chats.list("")?.iter().map(|c| (c.id, c.created)).collect();
                    Ok((chats, began))
                })?;
                let Some(created) = began.get(&number()?) else {
                    return Ok(None);
                };
                let (worker, all) = chats.get(number()?)?;
                serde_json::to_vec(&ChatData {
                    worker,
                    created: *created,
                    exchanges: all
                        .into_iter()
                        .map(|e| Said {
                            question: e.question,
                            answer: e.answer,
                        })
                        .collect(),
                })
            }
            Kind::Note => {
                let id = number()?;
                let Some(n) = self.notes()?.iter().find(|n| n.id == id) else {
                    return Ok(None);
                };
                serde_json::to_vec(&NoteData {
                    worker: n.worker.clone(),
                    text: n.text.clone(),
                })
            }
            Kind::Worker => {
                let workers = self.workers()?;
                if !workers.names()?.iter().any(|n| n == reference) {
                    return Ok(None);
                }
                let active = workers.versions(reference)?.into_iter().find(|v| v.active);
                serde_json::to_vec(&WorkerData {
                    name: reference.into(),
                    model: workers.model(reference)?,
                    using: active.map_or(0, |v| v.number),
                })
            }
            Kind::Version => {
                let workers = self.workers()?;
                let (worker, number) = version_parts(reference)?;
                if !workers.names()?.iter().any(|n| n == worker) {
                    return Ok(None);
                }
                let all = workers.versions(worker)?;
                let Some(v) = all.into_iter().find(|v| v.number == number) else {
                    return Ok(None);
                };
                serde_json::to_vec(&VersionData {
                    worker: worker.into(),
                    model: workers.model(worker)?,
                    number,
                    created: v.created,
                    sha256: v.sha256,
                    note: v.note,
                    rejected: v.rejected,
                })
            }
            Kind::Correction => {
                let all = once(&self.corrections, || {
                    let all = Corrections::open(self.home)?.list()?;
                    Ok(all.into_iter().map(|c| (c.id, c)).collect())
                })?;
                let Some(c) = all.get(&number()?).cloned() else {
                    return Ok(None);
                };
                serde_json::to_vec(&CorrectionData {
                    created: c.created,
                    status: c.status,
                    may_train: c.may_train,
                    model: c.model,
                    language: c.language,
                    family: c.family,
                    prompt: c.prompt,
                    wrong: c.wrong,
                    right: c.right,
                    why: c.why,
                    source: c.source,
                    command: c.command,
                })
            }
            Kind::Change => {
                let id: u32 = reference.parse().context("a damaged reference")?;
                if !self.home.join(format!("changes/{id}.json")).is_file() {
                    return Ok(None);
                }
                let c = Changes::open(self.home)?.get(id)?;
                serde_json::to_vec(&ChangeData {
                    goal: c.goal,
                    worker: c.worker,
                    files: c.files,
                    repairs: c.repairs,
                    fixed: c.fixed,
                    remaining: c.remaining,
                    state: c.state,
                })
            }
            Kind::File | Kind::Task => bail!("a {} is not linked", kind.name()),
        }?;
        Ok(Some(bytes))
    }
}

/// What to call an item, from its content.
pub(crate) fn title(kind: Kind, name: &str, v: &Value) -> String {
    let text = |s: &Value| s.as_str().unwrap_or_default().to_string();
    let full = match kind {
        Kind::Chat => text(&v["exchanges"][0]["question"]),
        Kind::Note => text(&v["text"]),
        Kind::Worker => text(&v["name"]),
        Kind::Version => format!("{}, version {}", text(&v["worker"]), v["number"]),
        Kind::Correction => text(&v["prompt"]),
        Kind::Change => text(&v["goal"]),
        Kind::Task => text(&v["title"]),
        Kind::File => return name.to_string(),
    };
    let first = full.trim().lines().next().unwrap_or_default();
    first.chars().take(80).collect()
}

/// All text in an item. The code before a change is left out, because the code
/// after it is nearly the same.
pub(crate) fn text(v: &Value, out: &mut String) {
    match v {
        Value::String(s) => {
            out.push_str(s);
            out.push('\n');
        }
        Value::Array(all) => all.iter().for_each(|v| text(v, out)),
        Value::Object(all) => all
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "before" | "sha256"))
            .for_each(|(_, v)| text(v, out)),
        _ => {}
    }
}

/// What may be done with an item, unless somebody wrote it down.
pub(crate) fn rights(e: &Entry, main: &[u8]) -> String {
    if !e.rights.is_empty() {
        return e.rights.clone();
    }
    match e.kind {
        Kind::Worker | Kind::Version => {
            let v: Value = serde_json::from_slice(main).unwrap_or_default();
            format!(
                "Made from the model {}. The model is not included, and its licence also applies \
                 to what was trained from it.",
                remove_secrets(v["model"].as_str().unwrap_or("named inside")).0
            )
        }
        Kind::Change | Kind::Correction => {
            "May hold code of others. The licence of that code applies.".into()
        }
        Kind::File => "Nobody stated the rights. Ask before passing it on.".into(),
        Kind::Chat | Kind::Note | Kind::Task => {
            "Private text of the project's members. Ask them before passing it on.".into()
        }
    }
}

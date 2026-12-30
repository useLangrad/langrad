//! What a project holds: links, files, tasks and notes.

use crate::{
    Projects, Role,
    content::{self, Entry, FILE_LIMIT, Kind, NoteData, Sources, entries, read_entry, tidy},
    is_here, line, long, need, need_here, need_open, new_id, short, touch,
};
use anyhow::{Context, Result, ensure};
use learn::chats::Chats;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Most things in one project
pub(crate) const MOST_ITEMS: i64 = 10_000;
/// Most bytes of stored copies in one project
pub(crate) const MOST_STORED: i64 = 512 << 20;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Todo,
    Doing,
    Blocked,
    Done,
    Dropped,
}

impl TaskState {
    const ALL: [Self; 5] = [
        Self::Todo,
        Self::Doing,
        Self::Blocked,
        Self::Done,
        Self::Dropped,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Doing => "doing",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Dropped => "dropped",
        }
    }

    fn may_become(self, next: Self) -> bool {
        use TaskState::*;
        self == next
            || matches!(
                (self, next),
                (Todo, Doing | Done | Dropped)
                    | (Doing, Todo | Blocked | Done | Dropped)
                    | (Blocked, Doing | Dropped)
                    | (Done, Doing)
                    | (Dropped, Todo)
            )
    }
}

impl std::str::FromStr for TaskState {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|t| t.name() == s)
            .context("a task is todo, doing, blocked, done or dropped")
    }
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Task {
    pub title: String,
    pub detail: String,
    pub state: TaskState,
    pub worker: String,
    pub created: i64,
    pub changed: i64,
    pub revision: i64,
}

/// What is `None` stays as it is.
#[derive(Default, Clone)]
pub struct TaskChange {
    pub title: Option<String>,
    pub detail: Option<String>,
    pub worker: Option<String>,
    pub state: Option<TaskState>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Item {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// The linked original, or `None` when the project holds the content
    pub reference: Option<String>,
    pub added: i64,
    /// Size of a file
    pub bytes: Option<i64>,
    /// The original was erased or cannot be read
    pub missing: bool,
    pub rights: String,
    pub task: Option<Task>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Content {
    pub item: Item,
    pub content: Value,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Folder {
    pub id: String,
    pub path: String,
}

/// A note that a chat may use.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Memory {
    /// Its number among the notes saved outside projects, if it is one of them
    pub note: Option<i64>,
    /// Its item, if it belongs to a project
    pub item: Option<String>,
    pub worker: String,
    pub text: String,
    /// `None` for a note for all chats
    pub project: Option<String>,
}

/// Where a note saved outside projects is used.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct OwnNote {
    pub note: i64,
    pub worker: String,
    pub text: String,
    /// `all`, `project` or `none`
    pub scope: String,
    pub project: Option<String>,
}

pub(crate) fn task(db: &Connection, item: &str) -> Result<Task> {
    let (t, state) = db.query_row(
        "SELECT CAST(unseal(title) AS TEXT), CAST(unseal(detail) AS TEXT), state, worker,
             created, changed, revision FROM tasks WHERE item = ?1",
        [item],
        |r| {
            let t = Task {
                title: r.get(0)?,
                detail: r.get(1)?,
                state: TaskState::Todo,
                worker: r.get(3)?,
                created: r.get(4)?,
                changed: r.get(5)?,
                revision: r.get(6)?,
            };
            Ok((t, r.get::<_, String>(2)?))
        },
    )?;
    Ok(Task {
        state: state.parse()?,
        ..t
    })
}

pub(crate) fn add_task_row(db: &Connection, item: &str, t: &content::TaskData) -> Result<()> {
    db.execute(
        "INSERT INTO tasks (item, title, detail, state, worker, created, changed)
         VALUES (?1, seal(?2), seal(?3), ?4, ?5, ?6, ?7)",
        params![
            item,
            t.title,
            t.detail,
            t.state.name(),
            t.worker,
            t.created,
            t.changed
        ],
    )?;
    Ok(())
}

/// What to insert; the rest of the row is empty.
#[derive(Default)]
pub(crate) struct New<'a> {
    pub reference: Option<&'a str>,
    pub folder: Option<&'a str>,
    pub name: &'a str,
    pub rights: &'a str,
}

pub(crate) fn insert(
    db: &Connection,
    project: &str,
    kind: Kind,
    new: &New,
    now: i64,
) -> Result<String> {
    let id = new_id()?;
    db.execute(
        "INSERT INTO items (id, project, kind, reference, folder, name, rights, added)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            project,
            kind.name(),
            new.reference,
            new.folder,
            new.name,
            new.rights,
            now
        ],
    )?;
    Ok(id)
}

pub(crate) fn store(db: &Connection, item: &str, part: &str, bytes: &[u8]) -> Result<()> {
    db.execute(
        "INSERT INTO contents (item, part, bytes) VALUES (?1, ?2, seal(?3))",
        params![item, part, bytes],
    )?;
    Ok(())
}

/// Whether one more item with this many stored bytes fits.
fn room(db: &Connection, project: &str, bytes: usize) -> Result<()> {
    let (count, stored): (i64, i64) = db.query_row(
        "SELECT (SELECT count(*) FROM items WHERE project = ?1),
             (SELECT COALESCE(sum(length(c.bytes)), 0) FROM contents c
              JOIN items i ON i.id = c.item WHERE i.project = ?1)",
        [project],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    ensure!(
        count < MOST_ITEMS,
        "a project can hold {MOST_ITEMS} things; start another one"
    );
    ensure!(
        bytes == 0 || stored + bytes as i64 <= MOST_STORED,
        "a project can store {} MB; link files from a folder instead",
        MOST_STORED >> 20
    );
    Ok(())
}

fn entry(db: &Connection, project: &str, item: &str) -> Result<Entry> {
    db.query_row(
        &format!("{} WHERE i.project = ?1 AND i.id = ?2", content::ENTRY),
        [project, item],
        read_entry,
    )
    .optional()?
    .with_context(|| format!("this project has no item {}", short(item)))
}

fn view(db: &Connection, sources: &Sources, e: &Entry) -> Result<Item> {
    let mut item = Item {
        id: e.id.clone(),
        kind: e.kind,
        title: e.name.clone(),
        reference: e.reference.clone(),
        added: e.added,
        bytes: None,
        missing: false,
        rights: e.rights.clone(),
        task: None,
    };
    if e.kind == Kind::File {
        item.bytes = match (&e.folder, &e.reference) {
            (Some(folder), Some(inner)) => std::fs::symlink_metadata(folder.join(inner))
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len() as i64),
            _ => db
                .query_row(
                    "SELECT length(unseal(bytes)) FROM contents WHERE item = ?1 AND part = 'main'",
                    [&e.id],
                    |r| r.get(0),
                )
                .optional()?,
        };
        item.missing = item.bytes.is_none();
        if item.rights.is_empty() {
            item.rights = content::rights(e, b"");
        }
        return Ok(item);
    }
    // One damaged original must not hide the rest of the project.
    match sources.main(e) {
        Ok(Some(bytes)) => {
            let v: Value = serde_json::from_slice(&bytes)?;
            item.title = content::title(e.kind, &e.name, &v);
            item.rights = content::rights(e, &bytes);
        }
        _ => {
            item.missing = true;
            item.title = format!(
                "{} {}",
                e.kind.name(),
                e.reference.as_deref().unwrap_or_default()
            );
        }
    }
    if e.kind == Kind::Task {
        item.task = Some(task(db, &e.id)?);
    }
    Ok(item)
}

pub(crate) fn list(db: &Connection, home: &Path, project: &str) -> Result<Vec<Item>> {
    let sources = Sources::new(db, home);
    let all = entries(db, project)?;
    all.iter().map(|e| view(db, &sources, e)).collect()
}

pub(crate) fn folders(db: &Connection, project: &str) -> Result<Vec<Folder>> {
    let mut q = db.prepare("SELECT id, path FROM folders WHERE project = ?1 ORDER BY added, id")?;
    let all = q.query_map([project], |r| {
        Ok(Folder {
            id: r.get(0)?,
            path: r.get(1)?,
        })
    })?;
    Ok(all.collect::<rusqlite::Result<_>>()?)
}

/// Read a file the user chose, to store a copy: a normal file, not too large.
pub fn read_file(path: &Path) -> Result<Vec<u8>> {
    let name = path.file_name().context("give the path of a file")?;
    let folder = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.canonicalize(),
        _ => Path::new(".").canonicalize(),
    }
    .with_context(|| format!("opening {}", path.display()))?;
    content::read_limited(&folder.join(name), FILE_LIMIT)?
        .with_context(|| format!("there is no file {}", path.display()))
}

/// The real path of a folder that may be allowed.
pub fn allowed_folder(home: &Path, path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "give the whole path of the folder");
    let folder = path
        .canonicalize()
        .with_context(|| format!("opening {}", path.display()))?;
    ensure!(folder.is_dir(), "{} is not a folder", folder.display());
    let own = home.canonicalize()?;
    ensure!(
        !folder.starts_with(&own) && !own.starts_with(&folder),
        "{} holds the files of this app; choose a folder with only this project's files",
        folder.display()
    );
    if let Some(user) = std::env::home_dir().and_then(|h| h.canonicalize().ok()) {
        ensure!(
            !user.starts_with(&folder),
            "{} holds everything you have; choose a smaller folder",
            folder.display()
        );
        let library = user.join("Library");
        ensure!(
            !folder.starts_with(&library)
                || ["Mobile Documents", "CloudStorage"]
                    .iter()
                    .any(|d| folder.starts_with(library.join(d))),
            "{} belongs to other programs",
            folder.display()
        );
    }
    let text = folder.to_str().context("the folder name is not text")?;
    ensure!(
        !content::looks_secret(text),
        "{text} looks like a place for passwords or keys"
    );
    Ok(folder)
}

impl Projects {
    /// Link something saved on this computer. A chat or a note is in one
    /// project at a time, so linking it moves it; the rest can be in many.
    /// Only the person whose computer this is can link, because whoever sees
    /// the project then sees the original.
    pub fn link(
        &mut self,
        member: &str,
        project: &str,
        kind: Kind,
        reference: &str,
        now: i64,
    ) -> Result<String> {
        let home = self.home.clone();
        let tx = self.change()?;
        need_open(&tx, member, project)?;
        need_here(&tx, member)?;
        let reference = tidy(kind, reference)?;
        ensure!(
            Sources::new(&tx, &home)
                .original(kind, &reference)?
                .is_some(),
            "there is no {} {}",
            kind.name(),
            short(&reference)
        );
        let old: Option<String> = tx
            .query_row(
                "SELECT id FROM items WHERE project = ?1 AND kind = ?2 AND reference = ?3",
                [project, kind.name(), &reference],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = old {
            return Ok(id);
        }
        if matches!(kind, Kind::Chat | Kind::Note) {
            tx.execute(
                "UPDATE projects SET changed = ?3, revision = revision + 1 WHERE id IN
                     (SELECT project FROM items WHERE kind = ?1 AND reference = ?2)",
                params![kind.name(), reference, now],
            )?;
            tx.execute(
                "DELETE FROM items WHERE kind = ?1 AND reference = ?2",
                [kind.name(), &reference],
            )?;
        }
        if kind == Kind::Note {
            tx.execute("DELETE FROM kept_back WHERE note = ?1", [&reference])?;
        }
        let new = New {
            reference: Some(&reference),
            ..New::default()
        };
        room(&tx, project, 0)?;
        let id = insert(&tx, project, kind, &new, now)?;
        touch(&tx, project, now)?;
        tx.commit()?;
        Ok(id)
    }

    /// Take something out of a project. Returns whether that erased the only
    /// copy; a linked original stays where it is.
    pub fn remove(&mut self, member: &str, project: &str, item: &str, now: i64) -> Result<bool> {
        let tx = self.change()?;
        need_open(&tx, member, project)?;
        let e = entry(&tx, project, item)?;
        tx.execute("DELETE FROM items WHERE id = ?1", [&e.id])?;
        touch(&tx, project, now)?;
        tx.commit()?;
        Ok(e.reference.is_none())
    }

    /// Say what may be done with an item, such as its licence. Empty goes back
    /// to the usual text.
    pub fn set_rights(
        &mut self,
        member: &str,
        project: &str,
        item: &str,
        rights: &str,
        now: i64,
    ) -> Result<()> {
        let rights = long("the rights", rights, 1000)?;
        let tx = self.change()?;
        need_open(&tx, member, project)?;
        let e = entry(&tx, project, item)?;
        tx.execute(
            "UPDATE items SET rights = ?2 WHERE id = ?1",
            [&e.id, &rights],
        )?;
        touch(&tx, project, now)?;
        Ok(tx.commit()?)
    }

    /// One item with everything in it.
    pub fn read(&self, member: &str, project: &str, item: &str) -> Result<Content> {
        let tx = self.look()?;
        need(&tx, member, project, Role::Viewer)?;
        let e = entry(&tx, project, item)?;
        let sources = Sources::new(&tx, &self.home);
        let bytes = sources
            .main(&e)?
            .context("the original of this item no longer exists")?;
        let content = if e.kind == Kind::File {
            json!({ "text": String::from_utf8(bytes).ok() })
        } else {
            serde_json::from_slice(&bytes)?
        };
        Ok(Content {
            item: view(&tx, &sources, &e)?,
            content,
        })
    }

    /// An item as a file: the file itself, the trained add-on of a version, or
    /// the content of anything else as JSON.
    pub fn bytes(&self, member: &str, project: &str, item: &str) -> Result<Vec<u8>> {
        let tx = self.look()?;
        need(&tx, member, project, Role::Viewer)?;
        let e = entry(&tx, project, item)?;
        let sources = Sources::new(&tx, &self.home);
        let found = if e.kind == Kind::Version {
            sources.addon(&e)?
        } else {
            sources.main(&e)?
        };
        found.context("the original of this item no longer exists")
    }

    // Files

    /// Store a copy of a file in the project. The same file again changes
    /// nothing.
    pub fn add_file(
        &mut self,
        member: &str,
        project: &str,
        name: &str,
        bytes: &[u8],
        now: i64,
    ) -> Result<String> {
        content::check_path(name)?;
        ensure!(
            !content::looks_secret(name),
            "{name} looks like a file with passwords or keys"
        );
        ensure!(
            bytes.len() as u64 <= FILE_LIMIT,
            "a stored file can have {} MB; link it from a folder instead",
            FILE_LIMIT >> 20
        );
        let tx = self.change()?;
        need_open(&tx, member, project)?;
        let old: Option<(String, bool)> = tx
            .query_row(
                "SELECT i.id, COALESCE(unseal(c.bytes) = ?3, 0) FROM items i
                 LEFT JOIN contents c ON c.item = i.id AND c.part = 'main'
                 WHERE i.project = ?1 AND i.kind = 'file' AND i.name = ?2",
                params![project, name, bytes],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((id, same)) = old {
            ensure!(
                same,
                "this project already has another file named {name}; remove it first or choose another name"
            );
            return Ok(id);
        }
        let new = New {
            name,
            ..New::default()
        };
        room(&tx, project, bytes.len())?;
        let id = insert(&tx, project, Kind::File, &new, now)?;
        store(&tx, &id, "main", bytes)?;
        touch(&tx, project, now)?;
        tx.commit()?;
        Ok(id)
    }

    /// Allow a folder, so that files in it can be attached without copying.
    pub fn allow_folder(
        &mut self,
        member: &str,
        project: &str,
        path: &Path,
        now: i64,
    ) -> Result<String> {
        let home = self.home.clone();
        let tx = self.change()?;
        need_open(&tx, member, project)?;
        need_here(&tx, member)?;
        let folder = allowed_folder(&home, path)?;
        let folder = folder.to_str().context("the folder name is not text")?;
        let old: Option<String> = tx
            .query_row(
                "SELECT id FROM folders WHERE project = ?1 AND path = ?2",
                [project, folder],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = old {
            return Ok(id);
        }
        let id = new_id()?;
        tx.execute(
            "INSERT INTO folders VALUES (?1, ?2, ?3, ?4)",
            params![id, project, folder, now],
        )?;
        touch(&tx, project, now)?;
        tx.commit()?;
        Ok(id)
    }

    /// Take the permission for a folder back and detach its files.
    pub fn forget_folder(
        &mut self,
        member: &str,
        project: &str,
        folder: &str,
        now: i64,
    ) -> Result<()> {
        let tx = self.change()?;
        need_open(&tx, member, project)?;
        need_here(&tx, member)?;
        let n = tx.execute(
            "DELETE FROM folders WHERE project = ?1 AND id = ?2",
            [project, folder],
        )?;
        ensure!(n == 1, "this project has no folder {}", short(folder));
        touch(&tx, project, now)?;
        Ok(tx.commit()?)
    }

    /// Attach a file of an allowed folder without copying it.
    pub fn link_file(
        &mut self,
        member: &str,
        project: &str,
        folder: &str,
        path: &str,
        now: i64,
    ) -> Result<String> {
        content::check_path(path)?;
        let tx = self.change()?;
        need_open(&tx, member, project)?;
        need_here(&tx, member)?;
        let root: String = tx
            .query_row(
                "SELECT path FROM folders WHERE project = ?1 AND id = ?2",
                [project, folder],
                |r| r.get(0),
            )
            .optional()?
            .with_context(|| format!("this project has no folder {}", short(folder)))?;
        ensure!(
            !content::looks_secret(path),
            "{path} looks like a file with passwords or keys"
        );
        content::read_in_folder(Path::new(&root), path)?
            .with_context(|| format!("there is no file {path} in {root}"))?;
        let old: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT id, folder FROM items WHERE project = ?1 AND kind = 'file' AND name = ?2",
                [project, path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((id, from)) = old {
            ensure!(
                from.as_deref() == Some(folder),
                "this project already has another file named {path}; remove it first"
            );
            return Ok(id);
        }
        let new = New {
            reference: Some(path),
            folder: Some(folder),
            name: path,
            ..New::default()
        };
        room(&tx, project, 0)?;
        let id = insert(&tx, project, Kind::File, &new, now)?;
        touch(&tx, project, now)?;
        tx.commit()?;
        Ok(id)
    }

    // Tasks

    pub fn add_task(
        &mut self,
        member: &str,
        project: &str,
        title: &str,
        detail: &str,
        worker: &str,
        now: i64,
    ) -> Result<String> {
        let t = content::TaskData {
            title: line("the title", title, 200)?,
            detail: long("the details", detail, 20_000)?,
            state: TaskState::Todo,
            worker: long("the worker name", worker, 64)?,
            created: now,
            changed: now,
        };
        let tx = self.change()?;
        need_open(&tx, member, project)?;
        room(&tx, project, 0)?;
        let id = insert(&tx, project, Kind::Task, &New::default(), now)?;
        add_task_row(&tx, &id, &t)?;
        touch(&tx, project, now)?;
        tx.commit()?;
        Ok(id)
    }

    /// Change a task, if it is still at `revision`. Returns the new revision.
    pub fn change_task(
        &mut self,
        member: &str,
        project: &str,
        item: &str,
        revision: i64,
        change: &TaskChange,
        now: i64,
    ) -> Result<i64> {
        let title = change.title.as_deref().map(|t| line("the title", t, 200));
        let detail = change
            .detail
            .as_deref()
            .map(|t| long("the details", t, 20_000));
        let worker = change
            .worker
            .as_deref()
            .map(|t| long("the worker name", t, 64));
        let (title, detail, worker) =
            (title.transpose()?, detail.transpose()?, worker.transpose()?);
        let tx = self.change()?;
        need_open(&tx, member, project)?;
        let e = entry(&tx, project, item)?;
        ensure!(e.kind == Kind::Task, "this item is not a task");
        let old = task(&tx, item)?;
        ensure!(
            old.revision == revision,
            "somebody changed this task meanwhile; look at it again"
        );
        let state = change.state.unwrap_or(old.state);
        ensure!(
            old.state.may_become(state),
            "a task that is {} cannot become {}",
            old.state.name(),
            state.name()
        );
        tx.execute(
            "UPDATE tasks SET title = COALESCE(seal(?2), title), detail = COALESCE(seal(?3), detail),
                 worker = COALESCE(?4, worker), state = ?5, changed = ?6, revision = revision + 1
             WHERE item = ?1",
            params![item, title, detail, worker, state.name(), now],
        )?;
        touch(&tx, project, now)?;
        tx.commit()?;
        Ok(revision + 1)
    }

    // Notes and chats

    /// Remember a note that only chats of this project use, for one worker or
    /// for all if `worker` is empty.
    pub fn add_note(
        &mut self,
        member: &str,
        project: &str,
        worker: &str,
        text: &str,
        now: i64,
    ) -> Result<String> {
        let text = long("a note", text, 500)?;
        ensure!(!text.is_empty(), "there is nothing to remember");
        let worker = long("the worker name", worker, 64)?;
        let bytes = serde_json::to_vec(&NoteData { worker, text })?;
        let tx = self.change()?;
        need_open(&tx, member, project)?;
        room(&tx, project, bytes.len())?;
        let id = insert(&tx, project, Kind::Note, &New::default(), now)?;
        store(&tx, &id, "main", &bytes)?;
        touch(&tx, project, now)?;
        tx.commit()?;
        Ok(id)
    }

    /// Use a note saved outside projects in all chats again.
    pub fn note_for_all(&mut self, member: &str, note: i64, now: i64) -> Result<()> {
        let home = self.home.clone();
        let tx = self.change()?;
        need_here(&tx, member)?;
        let note = tidy(Kind::Note, &note.to_string())?;
        ensure!(
            Sources::new(&tx, &home)
                .original(Kind::Note, &note)?
                .is_some(),
            "there is no note {note}"
        );
        tx.execute(
            "UPDATE projects SET changed = ?2, revision = revision + 1 WHERE id IN
                 (SELECT project FROM items WHERE kind = 'note' AND reference = ?1)",
            params![note, now],
        )?;
        tx.execute(
            "DELETE FROM items WHERE kind = 'note' AND reference = ?1",
            [&note],
        )?;
        tx.execute("DELETE FROM kept_back WHERE note = ?1", [&note])?;
        Ok(tx.commit()?)
    }

    /// The notes saved outside projects, and where each is used.
    pub fn own_notes(&self, member: &str) -> Result<Vec<OwnNote>> {
        let tx = self.look()?;
        need_here(&tx, member)?;
        let mut out = Vec::new();
        for n in Sources::new(&tx, &self.home).notes()? {
            let id = n.id.to_string();
            let project: Option<String> = tx
                .query_row(
                    "SELECT i.project FROM items i JOIN access a
                         ON a.project = i.project AND a.person = ?1
                     WHERE i.kind = 'note' AND i.reference = ?2",
                    [member, &id],
                    |r| r.get(0),
                )
                .optional()?;
            let scope = match &project {
                Some(_) => "project",
                None if bound(&tx, &id)? => "none",
                None => "all",
            };
            out.push(OwnNote {
                note: n.id,
                worker: n.worker.clone(),
                text: n.text.clone(),
                scope: scope.into(),
                project,
            });
        }
        Ok(out)
    }

    /// Exactly the notes that a chat with `worker` in this project may use, or
    /// a chat outside projects for `None`: those of the project and those for
    /// all. Notes for all are private to the person whose computer this is, so
    /// other members get only the project's.
    pub fn memory(&self, member: &str, project: Option<&str>, worker: &str) -> Result<Vec<Memory>> {
        let tx = self.look()?;
        let here = is_here(&tx, member)?;
        if let Some(p) = project {
            need(&tx, member, p, Role::Viewer)?;
        }
        let sources = Sources::new(&tx, &self.home);
        let fits = |w: &str| w.is_empty() || w == worker;
        let mut out = Vec::new();
        if here {
            for n in sources.notes()?.iter().filter(|n| fits(&n.worker)) {
                if !bound(&tx, &n.id.to_string())? {
                    out.push(Memory {
                        note: Some(n.id),
                        item: None,
                        worker: n.worker.clone(),
                        text: n.text.clone(),
                        project: None,
                    });
                }
            }
        }
        for e in project.map_or_else(|| Ok(Vec::new()), |p| entries(&tx, p))? {
            if e.kind != Kind::Note {
                continue;
            }
            let Some(bytes) = sources.main(&e)? else {
                continue;
            };
            let n: NoteData = serde_json::from_slice(&bytes)?;
            if fits(&n.worker) {
                out.push(Memory {
                    note: e.reference.and_then(|r| r.parse().ok()),
                    item: Some(e.id),
                    worker: n.worker,
                    text: n.text,
                    project: Some(e.project),
                });
            }
        }
        Ok(out)
    }

    /// The project a saved chat belongs to, if the member may see it.
    pub fn project_of_chat(&self, member: &str, chat: i64) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT i.project FROM items i
                 JOIN access a ON a.project = i.project AND a.person = ?1
                 WHERE i.kind = 'chat' AND i.reference = ?2",
                [member, &chat.to_string()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Turn a restored chat into an ordinary one that can go on. Returns its
    /// number.
    pub fn continue_chat(
        &mut self,
        member: &str,
        project: &str,
        item: &str,
        now: i64,
    ) -> Result<i64> {
        need_open(&self.db, member, project)?;
        need_here(&self.db, member)?;
        // Creates or upgrades the file before it is attached.
        drop(Chats::open(&self.home)?);
        let file = self.home.join("chats.db");
        let file = file.to_str().context("the home folder name is not text")?;
        self.db
            .execute("ATTACH DATABASE ?1 AS saved", [file])
            .context("opening the saved chats")?;
        let done = self.move_chat(member, project, item, now);
        self.db.execute("DETACH DATABASE saved", [])?;
        done
    }

    /// SQLite commits both files together or neither.
    fn move_chat(&mut self, member: &str, project: &str, item: &str, now: i64) -> Result<i64> {
        let home = self.home.clone();
        let tx = self.change()?;
        need_open(&tx, member, project)?;
        let e = entry(&tx, project, item)?;
        ensure!(e.kind == Kind::Chat, "this item is not a chat");
        if let Some(number) = &e.reference {
            return Ok(number.parse()?);
        }
        let sources = Sources::new(&tx, &home);
        let bytes = sources.main(&e)?.context("the chat is missing")?;
        let chat: content::ChatData =
            serde_json::from_slice(&content::scrub(Kind::Chat, bytes)?.0)?;
        // A worker that is not on this computer cannot answer.
        let known = sources.original(Kind::Worker, &chat.worker)?.is_some();
        tx.execute(
            "INSERT INTO saved.chats (created, worker) VALUES (?1, ?2)",
            params![chat.created, if known { &chat.worker } else { "" }],
        )?;
        let number = tx.last_insert_rowid();
        for x in &chat.exchanges {
            tx.execute(
                "INSERT INTO saved.exchanges (chat, question, answer) VALUES (?1, seal(?2), seal(?3))",
                params![number, x.question, x.answer],
            )?;
        }
        tx.execute("DELETE FROM contents WHERE item = ?1", [item])?;
        tx.execute(
            "UPDATE items SET reference = ?2 WHERE id = ?1",
            [item, &number.to_string()],
        )?;
        touch(&tx, project, now)?;
        drop(sources);
        tx.commit()?;
        Ok(number)
    }
}

/// Whether a note is only for one project, or was before that went away.
fn bound(db: &Connection, note: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS (SELECT 1 FROM items WHERE kind = 'note' AND reference = ?1)
             OR EXISTS (SELECT 1 FROM kept_back WHERE note = ?1)",
        [note],
        |r| r.get(0),
    )?)
}

/// The bytes of a file that a page sent as base64.
pub fn decode(text: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .context("the file did not arrive as base64")
}

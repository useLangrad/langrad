//! Projects that group files, chats, notes, workers, tasks and versions.
//!
//! What already exists on this computer is linked, not copied: a project holds
//! its number or name, and erasing the original erases it here too. Everything
//! that exists only in a project is kept in `projects.db`, so each change,
//! a whole restore included, is one transaction. What notes, files, tasks and
//! restored chats say is encrypted there with the key of the chats; names of
//! projects and files are not.
//!
//! Every function takes the member who asks. A project that the member may not
//! see gives the same answers as one that does not exist.

mod archive;
mod content;
mod items;
mod search;
#[cfg(test)]
mod tests;

pub use archive::{Comparison, Restored, Saved};
pub use content::{
    FILE_LIMIT, Kind, check_path, folder_in_folder, looks_secret, read_in_folder_limited,
};
pub use items::{
    Content, Folder, Item, Memory, OwnNote, Task, TaskChange, TaskState, allowed_folder, decode,
    read_file,
};
pub use search::{Found, Hit, Query};

use anyhow::{Context, Result, anyhow, bail, ensure};
use learn::{chats::Chats, open_private, remove_secrets, seal::Seal};
use policy::{Action, Gate};
use rusqlite::{
    Connection, OptionalExtension, Row, Transaction, TransactionBehavior::Immediate,
    functions::FunctionFlags, params, types::ValueRef,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Viewer,
    Editor,
    Owner,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Editor => "editor",
            Self::Owner => "owner",
        }
    }
}

impl std::str::FromStr for Role {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        [Self::Viewer, Self::Editor, Self::Owner]
            .into_iter()
            .find(|r| r.name() == s)
            .context("a role is owner, editor or viewer")
    }
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub about: String,
    /// `active` or `archived`
    pub state: String,
    /// What the member who asks may do
    pub role: Role,
    pub created: i64,
    pub changed: i64,
    pub revision: i64,
    pub items: i64,
    pub members: i64,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// The person whose computer this is
    pub here: bool,
    pub blocked: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub here: bool,
    pub role: Role,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Details {
    pub project: Project,
    pub items: Vec<Item>,
    pub members: Vec<Member>,
    /// Only for the person whose computer this is
    pub folders: Vec<Folder>,
}

/// What deleting a project would do, and the code that approves exactly that.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Removal {
    pub name: String,
    pub items: i64,
    /// Items that exist only in the project and would be erased for good
    pub copies: i64,
    pub bytes: i64,
    pub approval: String,
}

pub struct Projects {
    home: PathBuf,
    db: Connection,
}

const STEPS: &[&str] = &["
    CREATE TABLE people (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        here INTEGER NOT NULL DEFAULT 0,
        blocked INTEGER NOT NULL DEFAULT 0 CHECK (blocked = 0 OR here = 0),
        added INTEGER NOT NULL
    );
    CREATE UNIQUE INDEX one_here ON people (here) WHERE here = 1;
    CREATE TABLE projects (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        about TEXT NOT NULL,
        state TEXT NOT NULL CHECK (state IN ('active', 'archived')),
        created INTEGER NOT NULL,
        changed INTEGER NOT NULL,
        revision INTEGER NOT NULL DEFAULT 1
    );
    CREATE TABLE members (
        project TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
        person TEXT NOT NULL REFERENCES people (id),
        role TEXT NOT NULL CHECK (role IN ('owner', 'editor', 'viewer')),
        since INTEGER NOT NULL,
        PRIMARY KEY (project, person)
    );
    CREATE INDEX projects_of_person ON members (person);
    -- Every query about projects goes through this.
    CREATE VIEW access AS
        SELECT m.project, m.person, m.role FROM members m
        JOIN people p ON p.id = m.person WHERE p.blocked = 0;
    CREATE TABLE folders (
        id TEXT PRIMARY KEY,
        project TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
        path TEXT NOT NULL,
        added INTEGER NOT NULL,
        UNIQUE (project, path)
    );
    CREATE TABLE items (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        id TEXT NOT NULL UNIQUE,
        project TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
        kind TEXT NOT NULL CHECK (kind IN
            ('chat', 'note', 'worker', 'version', 'correction', 'change', 'file', 'task')),
        -- the original, or NULL when the project holds the content itself
        reference TEXT,
        folder TEXT REFERENCES folders (id) ON DELETE CASCADE,
        -- only for files
        name TEXT NOT NULL DEFAULT '',
        rights TEXT NOT NULL DEFAULT '',
        added INTEGER NOT NULL
    );
    CREATE INDEX items_of_project ON items (project, seq);
    CREATE INDEX items_of_folder ON items (folder);
    CREATE UNIQUE INDEX linked_once ON items (project, kind, reference) WHERE reference IS NOT NULL;
    CREATE UNIQUE INDEX in_one_project ON items (kind, reference)
        WHERE reference IS NOT NULL AND kind IN ('chat', 'note');
    CREATE UNIQUE INDEX file_names ON items (project, name) WHERE kind = 'file';
    CREATE TABLE contents (
        item TEXT NOT NULL REFERENCES items (id) ON DELETE CASCADE,
        part TEXT NOT NULL CHECK (part IN ('main', 'data')),
        -- encrypted
        bytes BLOB NOT NULL,
        PRIMARY KEY (item, part)
    );
    CREATE TABLE tasks (
        item TEXT PRIMARY KEY REFERENCES items (id) ON DELETE CASCADE,
        -- encrypted, like the next
        title BLOB NOT NULL,
        detail BLOB NOT NULL,
        state TEXT NOT NULL CHECK (state IN ('todo', 'doing', 'blocked', 'done', 'dropped')),
        worker TEXT NOT NULL,
        created INTEGER NOT NULL,
        changed INTEGER NOT NULL,
        revision INTEGER NOT NULL DEFAULT 1
    );
    -- A private note of a project must not turn into one for all chats when
    -- the project goes away.
    CREATE TABLE kept_back (note TEXT PRIMARY KEY);
    CREATE TRIGGER keep_back AFTER DELETE ON items
        WHEN old.kind = 'note' AND old.reference IS NOT NULL
        BEGIN INSERT OR IGNORE INTO kept_back VALUES (old.reference); END;
"];

const PROJECT: &str =
    "SELECT p.id, p.name, p.about, p.state, a.role, p.created, p.changed, p.revision,
        (SELECT count(*) FROM items i WHERE i.project = p.id),
        (SELECT count(*) FROM access m WHERE m.project = p.id)
    FROM projects p JOIN access a ON a.project = p.id AND a.person = ?1";

fn read_project(r: &Row) -> rusqlite::Result<Project> {
    Ok(Project {
        id: r.get(0)?,
        name: r.get(1)?,
        about: r.get(2)?,
        state: r.get(3)?,
        role: read_role(r, 4)?,
        created: r.get(5)?,
        changed: r.get(6)?,
        revision: r.get(7)?,
        items: r.get(8)?,
        members: r.get(9)?,
    })
}

fn read_role(r: &Row, at: usize) -> rusqlite::Result<Role> {
    let text: String = r.get(at)?;
    text.parse()
        .map_err(|_| rusqlite::Error::InvalidColumnName(text))
}

fn new_id() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

/// What the member typed, short enough for an error text.
fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// One line without passwords or keys.
fn line(what: &str, text: &str, most: usize) -> Result<String> {
    let text = long(what, text, most)?;
    ensure!(!text.is_empty(), "{what} is empty");
    ensure!(!text.contains(char::is_control), "{what} must be one line");
    Ok(text)
}

fn long(what: &str, text: &str, most: usize) -> Result<String> {
    ensure!(
        text.len() <= most * 4 && text.chars().count() <= most,
        "{what} can have {most} characters"
    );
    Ok(remove_secrets(text.trim()).0)
}

/// The project, if the member may do this much with it.
fn need(db: &Connection, member: &str, project: &str, least: Role) -> Result<Project> {
    let found = db
        .query_row(
            &format!("{PROJECT} WHERE p.id = ?2"),
            [member, project],
            read_project,
        )
        .optional()?
        .with_context(|| format!("there is no project {}", short(project)))?;
    ensure!(
        found.role >= least,
        "you are {} of this project; this needs {}",
        found.role.name(),
        least.name()
    );
    Ok(found)
}

/// The same for changing what is in it.
fn need_open(db: &Connection, member: &str, project: &str) -> Result<Project> {
    let p = need(db, member, project, Role::Editor)?;
    ensure!(
        p.state == "active",
        "this project is archived; unarchive it first"
    );
    Ok(p)
}

/// Whether this is the person whose computer this is. Anyone else must be
/// known here and not blocked.
fn is_here(db: &Connection, member: &str) -> Result<bool> {
    db.query_row(
        "SELECT here FROM people WHERE id = ?1 AND blocked = 0",
        [member],
        |r| r.get(0),
    )
    .optional()?
    .context("you have no access to projects on this computer")
}

fn need_here(db: &Connection, member: &str) -> Result<()> {
    ensure!(
        is_here(db, member)?,
        "only the person whose computer this is can do that"
    );
    Ok(())
}

fn touch(db: &Connection, project: &str, now: i64) -> Result<()> {
    db.execute(
        "UPDATE projects SET changed = ?2, revision = revision + 1 WHERE id = ?1",
        params![project, now],
    )?;
    Ok(())
}

/// Names are compared only with projects the member owns: anything more would
/// tell about hidden ones.
fn name_taken(db: &Connection, member: &str, name: &str, except: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS (SELECT 1 FROM projects p JOIN access a ON a.project = p.id
         WHERE a.person = ?1 AND a.role = 'owner' AND p.name = ?2 AND p.id <> ?3)",
        [member, name, except],
        |r| r.get(0),
    )?)
}

fn new_project(db: &Connection, member: &str, name: &str, about: &str, now: i64) -> Result<String> {
    let id = new_id()?;
    db.execute(
        "INSERT INTO projects (id, name, about, state, created, changed)
         VALUES (?1, ?2, ?3, 'active', ?4, ?4)",
        params![id, name, about, now],
    )?;
    db.execute(
        "INSERT INTO members VALUES (?1, ?2, 'owner', ?3)",
        params![id, member, now],
    )?;
    Ok(id)
}

/// Gives SQL the functions `seal` and `unseal`, with the key of the chats. What
/// notes, files, tasks and chats say is only stored encrypted.
fn encrypt_with(db: &Connection, key: Seal) -> Result<()> {
    let key = Arc::new(key);
    let other = key.clone();
    let failed = |e: anyhow::Error| rusqlite::Error::UserFunctionError(e.into());
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY;
    db.create_scalar_function("seal", 1, flags, move |c| match c.get_raw(0) {
        ValueRef::Null => Ok(None),
        ValueRef::Text(b) | ValueRef::Blob(b) => key.close(b).map(Some).map_err(failed),
        _ => Err(failed(anyhow!("only text and bytes can be encrypted"))),
    })?;
    db.create_scalar_function("unseal", 1, flags, move |c| match c.get_raw(0) {
        ValueRef::Null => Ok(None),
        ValueRef::Blob(b) => other.read_bytes(b).map(Some).map_err(failed),
        _ => Err(failed(anyhow!("the stored copy is damaged"))),
    })?;
    Ok(())
}

impl Projects {
    pub fn open(home: &Path, now: i64) -> Result<Self> {
        let db = open_private(&home.join("projects.db"), STEPS)?;
        // The search index is a temporary table; it must not reach the disk.
        db.execute_batch("PRAGMA temp_store = MEMORY;")?;
        encrypt_with(&db, Chats::seal(home)?)?;
        db.execute(
            "INSERT OR IGNORE INTO people (id, name, here, added) VALUES (?1, 'Me', 1, ?2)",
            params![new_id()?, now],
        )?;
        Ok(Self {
            home: home.to_path_buf(),
            db,
        })
    }

    fn change(&mut self) -> Result<Transaction<'_>> {
        Ok(self.db.transaction_with_behavior(Immediate)?)
    }

    /// Everything read through it is from one moment.
    fn look(&self) -> Result<Transaction<'_>> {
        Ok(self.db.unchecked_transaction()?)
    }

    /// The id of the person whose computer this is.
    pub fn here(&self) -> Result<String> {
        Ok(self
            .db
            .query_row("SELECT id FROM people WHERE here = 1", [], |r| r.get(0))?)
    }

    // Projects

    pub fn list(&self, member: &str) -> Result<Vec<Project>> {
        is_here(&self.db, member)?;
        let mut q = self
            .db
            .prepare(&format!("{PROJECT} ORDER BY p.changed DESC, p.rowid DESC"))?;
        let all = q.query_map([member], read_project)?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create(&mut self, member: &str, name: &str, about: &str, now: i64) -> Result<String> {
        let (name, about) = (
            line("the name", name, 100)?,
            long("the description", about, 2000)?,
        );
        let tx = self.change()?;
        is_here(&tx, member)?;
        ensure!(
            !name_taken(&tx, member, &name, "")?,
            "you already have a project named {name}"
        );
        let id = new_project(&tx, member, &name, &about, now)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn show(&self, member: &str, project: &str) -> Result<Details> {
        let tx = self.look()?;
        let found = need(&tx, member, project, Role::Viewer)?;
        let mut q = tx.prepare(
            "SELECT p.id, p.name, p.here, a.role FROM access a JOIN people p ON p.id = a.person
             WHERE a.project = ?1 ORDER BY p.added, p.id",
        )?;
        let members = q
            .query_map([project], |r| {
                Ok(Member {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    here: r.get(2)?,
                    role: read_role(r, 3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Details {
            items: items::list(&tx, &self.home, project)?,
            folders: if is_here(&tx, member)? {
                items::folders(&tx, project)?
            } else {
                Vec::new()
            },
            project: found,
            members,
        })
    }

    /// Change the name, and the description unless it is `None`.
    pub fn rename(
        &mut self,
        member: &str,
        project: &str,
        name: &str,
        about: Option<&str>,
        now: i64,
    ) -> Result<()> {
        let name = line("the name", name, 100)?;
        let about = about
            .map(|a| long("the description", a, 2000))
            .transpose()?;
        let tx = self.change()?;
        need(&tx, member, project, Role::Owner)?;
        ensure!(
            !name_taken(&tx, member, &name, project)?,
            "you already have a project named {name}"
        );
        tx.execute(
            "UPDATE projects SET name = ?2, about = COALESCE(?3, about) WHERE id = ?1",
            params![project, name, about],
        )?;
        touch(&tx, project, now)?;
        Ok(tx.commit()?)
    }

    /// Archive a project, or take it out of the archive. Doing it again
    /// changes nothing.
    pub fn archive(&mut self, member: &str, project: &str, on: bool, now: i64) -> Result<()> {
        let tx = self.change()?;
        let old = need(&tx, member, project, Role::Owner)?;
        let state = if on { "archived" } else { "active" };
        if old.state != state {
            tx.execute(
                "UPDATE projects SET state = ?2 WHERE id = ?1",
                [project, state],
            )?;
            touch(&tx, project, now)?;
        }
        Ok(tx.commit()?)
    }

    pub fn removal(&self, member: &str, project: &str) -> Result<Removal> {
        let tx = self.look()?;
        removal(&tx, member, project)
    }

    /// Delete a project and what exists only in it. Linked chats, notes,
    /// workers and files stay where they are; notes that were only for this
    /// project are not used in any chat afterwards.
    pub fn delete(&mut self, member: &str, project: &str, approval: &str) -> Result<()> {
        // Before the record is opened, so that a hidden project leaves no trace.
        let now = removal(&self.db, member, project)?;
        let detail = if is_here(&self.db, member)? {
            format!("project {} with {} items", now.name, now.items)
        } else {
            "a project of another member".into()
        };
        let subject = deletion(&need(&self.db, member, project, Role::Owner)?);
        let gate = Gate::open(&self.home, "delete a project")?;
        gate.act_approved(Action::Delete, &detail, &subject, approval, || {
            let tx = self.change()?;
            ensure!(
                deletion(&need(&tx, member, project, Role::Owner)?) == subject,
                "the project changed since you looked; look again before deleting it"
            );
            tx.execute("DELETE FROM projects WHERE id = ?1", [project])?;
            Ok(tx.commit()?)
        })
    }

    // People

    /// The person whose computer this is sees everybody; others see those they
    /// share a project with.
    pub fn people(&self, member: &str) -> Result<Vec<Person>> {
        let here = is_here(&self.db, member)?;
        let mut q = self.db.prepare(
            "SELECT id, name, here, blocked FROM people WHERE ?2 OR id = ?1 OR id IN (
                 SELECT b.person FROM access a JOIN access b ON b.project = a.project
                 WHERE a.person = ?1)
             ORDER BY here DESC, added, id",
        )?;
        let all = q.query_map(params![member, here], |r| {
            Ok(Person {
                id: r.get(0)?,
                name: r.get(1)?,
                here: r.get(2)?,
                blocked: r.get(3)?,
            })
        })?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    /// Make somebody known here. They see nothing until a project is shared
    /// with them. A paired device brings its own `id`; adding it again only
    /// changes its name.
    pub fn add_person(
        &mut self,
        member: &str,
        name: &str,
        id: Option<&str>,
        now: i64,
    ) -> Result<String> {
        let name = line("the name", name, 100)?;
        let id = match id {
            Some(id) => {
                ensure!(
                    (1..=128).contains(&id.len())
                        && id
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
                    "a member id has up to 128 letters, digits, - and _"
                );
                id.to_string()
            }
            None => new_id()?,
        };
        let tx = self.change()?;
        need_here(&tx, member)?;
        tx.execute(
            "INSERT INTO people (id, name, added) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name",
            params![id, name, now],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Take away all access of somebody at once, for example of a lost device,
    /// or give it back. Whatever they own stays.
    pub fn block(&mut self, member: &str, person: &str, blocked: bool) -> Result<()> {
        let tx = self.change()?;
        need_here(&tx, member)?;
        ensure!(
            person != member,
            "you cannot block yourself on your own computer"
        );
        let n = tx.execute(
            "UPDATE people SET blocked = ?2 WHERE id = ?1",
            params![person, blocked],
        )?;
        ensure!(n == 1, "there is no member {}", short(person));
        Ok(tx.commit()?)
    }

    /// Give somebody a role, or change it.
    pub fn share(
        &mut self,
        member: &str,
        project: &str,
        person: &str,
        role: Role,
        now: i64,
    ) -> Result<()> {
        let tx = self.change()?;
        need(&tx, member, project, Role::Owner)?;
        let known: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM people WHERE id = ?1 AND blocked = 0)",
            [person],
            |r| r.get(0),
        )?;
        ensure!(known, "there is no member {}", short(person));
        tx.execute(
            "INSERT INTO members VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (project, person) DO UPDATE SET role = excluded.role",
            params![project, person, role.name(), now],
        )?;
        keep_an_owner(&tx, project)?;
        touch(&tx, project, now)?;
        Ok(tx.commit()?)
    }

    /// Take somebody out of a project. Everybody may leave by themselves.
    pub fn unshare(&mut self, member: &str, project: &str, person: &str, now: i64) -> Result<()> {
        let least = if member == person {
            Role::Viewer
        } else {
            Role::Owner
        };
        let tx = self.change()?;
        need(&tx, member, project, least)?;
        let n = tx.execute(
            "DELETE FROM members WHERE project = ?1 AND person = ?2",
            [project, person],
        )?;
        ensure!(n == 1, "{} is not in this project", short(person));
        keep_an_owner(&tx, project)?;
        touch(&tx, project, now)?;
        Ok(tx.commit()?)
    }
}

/// Checked after a change and before it is committed. A blocked owner does not
/// count: nobody could manage the project.
fn keep_an_owner(db: &Connection, project: &str) -> Result<()> {
    let any: bool = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM access WHERE project = ?1 AND role = 'owner')",
        [project],
        |r| r.get(0),
    )?;
    if !any {
        bail!("a project needs an owner; make somebody else owner first");
    }
    Ok(())
}

fn deletion(p: &Project) -> String {
    format!("project\0{}\0{}", p.id, p.revision)
}

fn removal(db: &Connection, member: &str, project: &str) -> Result<Removal> {
    let p = need(db, member, project, Role::Owner)?;
    let (copies, bytes) = db.query_row(
        "SELECT count(*), COALESCE(sum((SELECT sum(length(c.bytes)) FROM contents c
                                        WHERE c.item = i.id)), 0)
         FROM items i WHERE i.project = ?1 AND i.reference IS NULL",
        [project],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(Removal {
        approval: policy::approval(Action::Delete, &deletion(&p)),
        name: p.name,
        items: p.items,
        copies,
        bytes,
    })
}

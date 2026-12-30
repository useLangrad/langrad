//! The one place that decides what a worker may do, and the record of
//! everything it did. Whatever acts for a worker goes through [`Gate`].

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;

/// Every kind of thing a worker can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Copy a project into a closed folder, without secrets
    CopyProject,
    /// Run the copy's tests in the sandbox
    RunTests,
    /// Ask a model on this computer
    AskModel,
    /// Put back what a worker changed
    Undo,
    /// Read through a connector tool that the person turned on, when the
    /// person asks for it
    UseConnector,
    /// Take away a server made by others, with everything kept for it
    RemoveConnector,
    /// Start or contact a server made by others for the first time
    AddConnector,
    /// Write into the user's own project
    WriteProject,
    Delete,
    Send,
    Publish,
    Pay,
}

impl Action {
    pub const ALL: [Self; 12] = [
        Self::CopyProject,
        Self::RunTests,
        Self::AskModel,
        Self::Undo,
        Self::UseConnector,
        Self::RemoveConnector,
        Self::AddConnector,
        Self::WriteProject,
        Self::Delete,
        Self::Send,
        Self::Publish,
        Self::Pay,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::CopyProject => "copy project",
            Self::RunTests => "run tests",
            Self::AskModel => "ask model",
            Self::Undo => "undo",
            Self::UseConnector => "use connector",
            Self::RemoveConnector => "remove connector",
            Self::AddConnector => "add connector",
            Self::WriteProject => "change project",
            Self::Delete => "delete",
            Self::Send => "send",
            Self::Publish => "publish",
            Self::Pay => "pay",
        }
    }

    /// Whether the user must say yes to this exact action first. Only what
    /// stays in closed copies, or restores, goes without. A connector tool
    /// only reads, is off until the person turns it on, and is used once when
    /// the person asks for it; one that writes would need its own action here.
    /// Adding a server made by others runs their program or contacts their
    /// address, so it needs a yes to exactly that command or address.
    /// A new kind of action does not compile until it is decided here.
    pub fn needs_approval(self) -> bool {
        match self {
            Self::CopyProject
            | Self::RunTests
            | Self::AskModel
            | Self::Undo
            | Self::UseConnector
            | Self::RemoveConnector => false,
            Self::AddConnector
            | Self::WriteProject
            | Self::Delete
            | Self::Send
            | Self::Publish
            | Self::Pay => true,
        }
    }
}

/// The code a user gives to approve one action on one subject. The subject
/// must describe everything that matters, so that any difference changes it.
pub fn approval(action: Action, subject: &str) -> String {
    let all = format!("{}\0{subject}", action.name());
    let digest = Sha256::digest(all.as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// Lets the actions of one job through, or not, and records them.
pub struct Gate {
    db: Connection,
    job: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Entry {
    pub job: i64,
    pub about: String,
    pub time: i64,
    pub action: String,
    pub detail: String,
    /// done, refused, failed, or started if the program was stopped
    pub result: String,
}

fn open(home: &Path) -> Result<Connection> {
    learn::open_private(
        &home.join("activity.db"),
        &["CREATE TABLE jobs (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               about TEXT NOT NULL
           );
           CREATE TABLE actions (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               job INTEGER NOT NULL REFERENCES jobs (id) ON DELETE CASCADE,
               time INTEGER NOT NULL,
               action TEXT NOT NULL,
               detail TEXT NOT NULL,
               result TEXT NOT NULL
           );"],
    )
}

impl Gate {
    pub fn open(home: &Path, about: &str) -> Result<Self> {
        let db = open(home)?;
        db.execute("INSERT INTO jobs (about) VALUES (?1)", [about])?;
        let job = db.last_insert_rowid();
        Ok(Self { db, job })
    }

    /// Do `work` if the action is allowed. `detail` is for the record.
    pub fn act<T>(
        &self,
        action: Action,
        detail: &str,
        work: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.decide(action, detail, !action.needs_approval(), work)
    }

    /// Do `work` only if `code` approves this action on exactly this subject.
    /// The caller must see to it that the same subject cannot be used twice.
    pub fn act_approved<T>(
        &self,
        action: Action,
        detail: &str,
        subject: &str,
        code: &str,
        work: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.decide(action, detail, code == approval(action, subject), work)
    }

    fn decide<T>(
        &self,
        action: Action,
        detail: &str,
        allowed: bool,
        work: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        // Recorded before it happens: without a record there is no action.
        let first = if allowed { "started" } else { "refused" };
        self.db.execute(
            "INSERT INTO actions (job, time, action, detail, result) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![self.job, learn::now()?, action.name(), detail, first],
        )?;
        if !allowed {
            bail!(
                "not approved: to {} needs your yes for exactly this; nothing was done",
                action.name()
            );
        }
        let id = self.db.last_insert_rowid();
        let result = work();
        let word = if result.is_ok() { "done" } else { "failed" };
        self.db
            .execute(
                "UPDATE actions SET result = ?2 WHERE id = ?1",
                params![id, word],
            )
            .context("recording the action")?;
        result
    }
}

/// The newest `most` actions, oldest first.
pub fn activity(home: &Path, most: u32) -> Result<Vec<Entry>> {
    let db = open(home)?;
    let mut q = db.prepare(
        "SELECT job, about, time, action, detail, result FROM actions
         JOIN jobs ON jobs.id = job ORDER BY actions.id DESC LIMIT ?1",
    )?;
    let rows = q.query_map([most], |r| {
        Ok(Entry {
            job: r.get(0)?,
            about: r.get(1)?,
            time: r.get(2)?,
            action: r.get(3)?,
            detail: r.get(4)?,
            result: r.get(5)?,
        })
    })?;
    let mut all = rows.collect::<Result<Vec<_>, _>>()?;
    all.reverse();
    Ok(all)
}

/// Erase the whole record.
pub fn erase(home: &Path) -> Result<()> {
    open(home)?.execute("DELETE FROM jobs", [])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(std::path::PathBuf);
    impl Home {
        fn new(name: &str) -> Self {
            Self(std::env::temp_dir().join(format!("langrad-{name}-{}", std::process::id())))
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn what_reaches_outside_needs_a_yes_for_exactly_that() {
        let home = Home::new("policy");
        let gate = Gate::open(&home.0, "test").unwrap();
        for a in Action::ALL {
            let mut ran = false;
            let result = gate.act(a, "x", || {
                ran = true;
                Ok(())
            });
            assert_eq!(result.is_ok(), !a.needs_approval(), "{a:?}");
            assert_eq!(ran, !a.needs_approval(), "{a:?}");
        }
        let code = approval(Action::Send, "hello to Ann");
        let send = |action, subject, code: &str| {
            gate.act_approved(action, "x", subject, code, || Ok(()))
                .is_ok()
        };
        assert!(send(Action::Send, "hello to Ann", &code));
        assert!(!send(Action::Send, "hello to Bob", &code));
        assert!(!send(Action::Publish, "hello to Ann", &code));
        assert!(!send(Action::Send, "hello to Ann", ""));
    }

    #[test]
    fn everything_is_recorded_and_can_be_erased() {
        let home = Home::new("record");
        let gate = Gate::open(&home.0, "job one").unwrap();
        gate.act(Action::RunTests, "a", || Ok(())).unwrap();
        assert!(
            gate.act(Action::RunTests, "b", || -> Result<()> { bail!("no") })
                .is_err()
        );
        assert!(gate.act(Action::Pay, "c", || Ok(())).is_err());
        let second = Gate::open(&home.0, "job two").unwrap();
        second
            .act(Action::AskModel, "d", || {
                let now = activity(&home.0, 1)?;
                assert_eq!(now[0].result, "started");
                Ok(())
            })
            .unwrap();
        let all = activity(&home.0, 10).unwrap();
        let short: Vec<_> = all
            .iter()
            .map(|e| (e.about.as_str(), e.detail.as_str(), e.result.as_str()))
            .collect();
        assert_eq!(
            short,
            [
                ("job one", "a", "done"),
                ("job one", "b", "failed"),
                ("job one", "c", "refused"),
                ("job two", "d", "done"),
            ]
        );
        assert_eq!(activity(&home.0, 1).unwrap()[0].detail, "d");
        erase(&home.0).unwrap();
        assert!(activity(&home.0, 10).unwrap().is_empty());
    }
}

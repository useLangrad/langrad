//! Workers and their trained versions.
//!
//! A version's file is copied in once and never changed. Keeping and undoing
//! only add a line to a journal, so undo survives restarts and crashes, and
//! nothing that was kept before is lost.

use crate::{now, open_private};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Version {
    /// 1, 2, 3 and so on for each worker; the untrained model is version 0
    pub number: i64,
    pub created: i64,
    pub sha256: String,
    pub note: String,
    pub active: bool,
    pub rejected: bool,
}

/// What a worker should run right now.
#[derive(Debug, PartialEq)]
pub struct Active {
    pub model: String,
    pub number: i64,
    pub adapter: Option<PathBuf>,
    /// Newer kept versions skipped because their file is missing or damaged.
    pub damaged: Vec<i64>,
}

pub struct Workers {
    db: Connection,
    files: PathBuf,
}

fn digest(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(format!("{:x}", hash.finalize())),
            n => hash.update(&buffer[..n]),
        }
    }
}

impl Workers {
    pub fn open(home: &Path) -> Result<Self> {
        let db = open_private(
            &home.join("workers.db"),
            &[
                "CREATE TABLE workers (name TEXT PRIMARY KEY, model TEXT NOT NULL);
             CREATE TABLE versions (
                 worker TEXT NOT NULL REFERENCES workers (name),
                 number INTEGER NOT NULL CHECK (number > 0),
                 created INTEGER NOT NULL,
                 sha256 TEXT NOT NULL,
                 note TEXT NOT NULL,
                 rejected INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (worker, number)
             );
             CREATE TABLE journal (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 worker TEXT NOT NULL REFERENCES workers (name),
                 at INTEGER NOT NULL,
                 -- a version number to keep, or NULL to undo the last keep
                 keep INTEGER,
                 FOREIGN KEY (worker, keep) REFERENCES versions (worker, number)
             );",
            ],
        )?;
        Ok(Self {
            db,
            files: home.join("workers"),
        })
    }

    pub fn create(&self, name: &str, model: &str) -> Result<()> {
        ensure!(
            !name.is_empty()
                && name.len() <= 64
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "a worker name may use letters, digits, - and _"
        );
        let n = self.db.execute(
            "INSERT OR IGNORE INTO workers VALUES (?1, ?2)",
            params![name, model],
        )?;
        ensure!(n == 1, "worker {name} already exists");
        Ok(())
    }

    pub fn names(&self) -> Result<Vec<String>> {
        let mut q = self.db.prepare("SELECT name FROM workers ORDER BY name")?;
        let all = q.query_map([], |r| r.get(0))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    pub fn model(&self, worker: &str) -> Result<String> {
        self.db
            .query_row("SELECT model FROM workers WHERE name = ?1", [worker], |r| {
                r.get(0)
            })
            .optional()?
            .with_context(|| {
                format!("there is no worker {worker}; run `langrad worker create {worker}`")
            })
    }

    fn file(&self, worker: &str, number: i64) -> PathBuf {
        self.files
            .join(worker)
            .join(format!("{number}.safetensors"))
    }

    /// Kept versions, oldest first, after applying every undo.
    fn kept(&self, worker: &str) -> Result<Vec<i64>> {
        let mut q = self
            .db
            .prepare("SELECT keep FROM journal WHERE worker = ?1 ORDER BY id")?;
        let mut kept = Vec::new();
        for entry in q.query_map([worker], |r| r.get::<_, Option<i64>>(0))? {
            match entry? {
                Some(n) => kept.push(n),
                None => {
                    kept.pop();
                }
            }
        }
        Ok(kept)
    }

    /// Copy a trained add-on in as a new version. It is not used until kept.
    pub fn add(&mut self, worker: &str, adapter: &Path, note: &str) -> Result<i64> {
        self.model(worker)?;
        let folder = self.files.join(worker);
        fs::create_dir_all(&folder)?;
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let number: i64 = tx.query_row(
            "SELECT COALESCE(MAX(number), 0) + 1 FROM versions WHERE worker = ?1",
            [worker],
            |r| r.get(0),
        )?;
        let partial = folder.join("new.partial");
        fs::copy(adapter, &partial).with_context(|| format!("copying {}", adapter.display()))?;
        // Windows only writes a file out that was opened for writing.
        let copied = fs::OpenOptions::new().write(true).open(&partial)?;
        copied.sync_all()?;
        drop(copied);
        let sha256 = digest(&partial)?;
        fs::rename(&partial, folder.join(format!("{number}.safetensors")))?;
        tx.execute(
            "INSERT INTO versions (worker, number, created, sha256, note)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![worker, number, now()?, sha256, note],
        )?;
        tx.commit()?;
        Ok(number)
    }

    fn intact(&self, worker: &str, number: i64) -> Result<bool> {
        let expected: Option<String> = self
            .db
            .query_row(
                "SELECT sha256 FROM versions WHERE worker = ?1 AND number = ?2",
                params![worker, number],
                |r| r.get(0),
            )
            .optional()?;
        let expected = expected.with_context(|| format!("{worker} has no version {number}"))?;
        Ok(digest(&self.file(worker, number)).is_ok_and(|d| d == expected))
    }

    /// Start using a version.
    pub fn keep(&self, worker: &str, number: i64) -> Result<()> {
        self.model(worker)?;
        ensure!(
            self.intact(worker, number)?,
            "version {number} is missing or damaged; nothing was changed"
        );
        ensure!(
            self.kept(worker)?.last() != Some(&number),
            "{worker} already uses version {number}"
        );
        self.note(worker, Some(number))
    }

    /// Refuse a version and erase its file. One that undo could return to must
    /// be undone first.
    pub fn reject(&self, worker: &str, number: i64) -> Result<()> {
        self.model(worker)?;
        ensure!(
            !self.kept(worker)?.contains(&number),
            "version {number} is in use, or undo could return to it; undo first"
        );
        let n = self.db.execute(
            "UPDATE versions SET rejected = 1 WHERE worker = ?1 AND number = ?2",
            params![worker, number],
        )?;
        ensure!(n == 1, "{worker} has no version {number}");
        match fs::remove_file(self.file(worker, number)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Go back to what was used before the last keep.
    pub fn undo(&self, worker: &str) -> Result<()> {
        self.model(worker)?;
        ensure!(
            !self.kept(worker)?.is_empty(),
            "{worker} already uses the untrained model; there is nothing to undo"
        );
        self.note(worker, None)
    }

    fn note(&self, worker: &str, keep: Option<i64>) -> Result<()> {
        self.db.execute(
            "INSERT INTO journal (worker, at, keep) VALUES (?1, ?2, ?3)",
            params![worker, now()?, keep],
        )?;
        Ok(())
    }

    /// The version to run, checked against its digest. A damaged one is
    /// skipped in favour of the version kept before it.
    pub fn active(&self, worker: &str) -> Result<Active> {
        let model = self.model(worker)?;
        let mut damaged = Vec::new();
        for number in self.kept(worker)?.into_iter().rev() {
            if self.intact(worker, number)? {
                return Ok(Active {
                    model,
                    number,
                    adapter: Some(self.file(worker, number)),
                    damaged,
                });
            }
            damaged.push(number);
        }
        Ok(Active {
            model,
            number: 0,
            adapter: None,
            damaged,
        })
    }

    pub fn versions(&self, worker: &str) -> Result<Vec<Version>> {
        self.model(worker)?;
        let active = self.kept(worker)?.last().copied();
        let mut q = self.db.prepare(
            "SELECT number, created, sha256, note, rejected FROM versions WHERE worker = ?1 ORDER BY number",
        )?;
        let rows = q.query_map([worker], |r| {
            let number = r.get(0)?;
            Ok(Version {
                number,
                created: r.get(1)?,
                sha256: r.get(2)?,
                note: r.get(3)?,
                active: Some(number) == active,
                rejected: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Home;

    fn setup(name: &str) -> (Home, Workers) {
        let home = Home::new(name);
        let mut w = Workers::open(&home.0).unwrap();
        w.create("dev", "tiny").unwrap();
        for text in ["one", "two"] {
            let p = home.0.join("trained");
            fs::write(&p, text).unwrap();
            w.add("dev", &p, text).unwrap();
        }
        (home, w)
    }

    fn text(a: &Active) -> String {
        fs::read_to_string(a.adapter.as_ref().unwrap()).unwrap()
    }

    #[test]
    fn undo_goes_back_and_survives_a_restart() {
        let (home, w) = setup("undo");
        assert_eq!(w.active("dev").unwrap().number, 0, "used before being kept");
        assert!(w.undo("dev").is_err());
        w.keep("dev", 1).unwrap();
        w.keep("dev", 2).unwrap();
        assert!(w.keep("dev", 2).is_err());
        assert_eq!(text(&w.active("dev").unwrap()), "two");
        w.undo("dev").unwrap();
        drop(w);
        let w = Workers::open(&home.0).unwrap();
        assert_eq!(text(&w.active("dev").unwrap()), "one");
        w.undo("dev").unwrap();
        assert_eq!(w.active("dev").unwrap().adapter, None);
        // An undone version is still there and can be kept again.
        w.keep("dev", 2).unwrap();
        let all = w.versions("dev").unwrap();
        assert_eq!(
            all.iter().map(|v| v.active).collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn rejected_versions_are_erased_and_cannot_be_kept() {
        let (_home, w) = setup("reject");
        w.keep("dev", 1).unwrap();
        w.keep("dev", 2).unwrap();
        assert!(w.reject("dev", 2).is_err());
        assert!(w.reject("dev", 1).is_err(), "undo would have nowhere to go");
        assert!(w.reject("dev", 9).is_err());
        w.undo("dev").unwrap();
        w.reject("dev", 2).unwrap();
        assert!(!w.file("dev", 2).exists());
        assert!(w.keep("dev", 2).is_err());
        assert_eq!(text(&w.active("dev").unwrap()), "one");
    }

    #[test]
    fn damaged_versions_are_never_used() {
        let (_home, w) = setup("damaged");
        w.keep("dev", 1).unwrap();
        w.keep("dev", 2).unwrap();
        fs::write(w.file("dev", 2), "twO").unwrap();
        let a = w.active("dev").unwrap();
        assert_eq!((a.number, a.damaged), (1, vec![2]));
        w.undo("dev").unwrap();
        assert!(w.keep("dev", 2).is_err());
        fs::remove_file(w.file("dev", 1)).unwrap();
        let a = w.active("dev").unwrap();
        assert_eq!((a.number, a.damaged), (0, vec![1]));
    }

    #[test]
    fn workers_are_separate_and_names_are_safe() {
        let (_home, w) = setup("names");
        w.create("other", "tiny").unwrap();
        w.keep("dev", 1).unwrap();
        assert_eq!(w.active("other").unwrap().number, 0);
        assert!(w.keep("other", 1).is_err());
        assert!(w.active("nobody").is_err());
        assert!(w.create("dev", "tiny").is_err());
        for bad in ["", "../x", "a/b", "a b", "."] {
            assert!(w.create(bad, "tiny").is_err(), "{bad:?}");
        }
    }
}

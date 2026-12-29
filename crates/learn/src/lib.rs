//! Corrections a person made, kept on their own computer.
//!
//! A correction is used for training only when it was reviewed and approved,
//! and training was separately allowed. Forgetting erases its text for good
//! but keeps a note of which trained versions had used it.

pub mod chats;
pub mod seal;
mod secrets;
pub mod versions;

use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use std::{fs, path::Path, time::SystemTime};

pub use secrets::remove as remove_secrets;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Correction {
    pub id: i64,
    /// Seconds since 1970
    pub created: i64,
    /// `waiting`, `approved` or `rejected`
    pub status: String,
    pub may_train: bool,
    pub model: String,
    pub language: String,
    pub family: String,
    pub prompt: String,
    pub wrong: String,
    pub right: String,
    pub why: String,
    /// Which version of which code the problem was in
    pub source: String,
    /// What to run to see the problem
    pub command: String,
}

/// What a person supplies; everything else is filled in when saving.
#[derive(Default, Clone)]
pub struct New {
    pub model: String,
    pub language: String,
    pub family: String,
    pub prompt: String,
    pub wrong: String,
    pub right: String,
    pub why: String,
    /// Which version of which code the problem was in
    pub source: String,
    /// What to run to see the problem
    pub command: String,
}

/// Open a database only this user can read. Each step changes its tables once;
/// a new version of the app adds steps at the end and never edits old ones.
pub fn open_private(path: &Path, steps: &[&str]) -> Result<Connection> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    let mut db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    // secure_delete overwrites deleted text instead of leaving it in the file.
    db.execute_batch("PRAGMA secure_delete = ON; PRAGMA foreign_keys = ON;")?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(
        version <= steps.len() as i64,
        "{} was made by a newer version of this app",
        path.display()
    );
    for step in &steps[version as usize..] {
        tx.execute_batch(step)?;
    }
    tx.pragma_update(None, "user_version", steps.len() as i64)?;
    tx.commit()?;
    Ok(db)
}

pub struct Corrections(Connection);

const FIELDS: &str = "id, created, status, may_train, model, language, family, prompt, wrong, right_, why, \
     source, command";

fn read(r: &Row) -> rusqlite::Result<Correction> {
    Ok(Correction {
        id: r.get(0)?,
        created: r.get(1)?,
        status: r.get(2)?,
        may_train: r.get(3)?,
        model: r.get(4)?,
        language: r.get(5)?,
        family: r.get(6)?,
        prompt: r.get(7)?,
        wrong: r.get(8)?,
        right: r.get(9)?,
        why: r.get(10)?,
        source: r.get(11)?,
        command: r.get(12)?,
    })
}

/// Seconds since 1970.
pub fn now() -> Result<i64> {
    let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?;
    Ok(t.as_secs() as i64)
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Corrections {
    pub fn open(home: &Path) -> Result<Self> {
        let db = open_private(
            &home.join("corrections.db"),
            &[
                "CREATE TABLE corrections (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     created INTEGER NOT NULL,
                     status TEXT NOT NULL CHECK (status IN ('waiting', 'approved', 'rejected')),
                     may_train INTEGER NOT NULL DEFAULT 0
                         CHECK (may_train = 0 OR status = 'approved'),
                     model TEXT NOT NULL, language TEXT NOT NULL, family TEXT NOT NULL,
                     prompt TEXT NOT NULL, wrong TEXT NOT NULL, right_ TEXT NOT NULL,
                     why TEXT NOT NULL
                 );
                 CREATE TABLE used (
                     correction INTEGER NOT NULL,
                     run TEXT NOT NULL,
                     PRIMARY KEY (correction, run)
                 );",
                "ALTER TABLE corrections ADD COLUMN source TEXT NOT NULL DEFAULT '';
               ALTER TABLE corrections ADD COLUMN command TEXT NOT NULL DEFAULT '';",
            ],
        )?;
        Ok(Self(db))
    }

    /// Save a correction for review. Returns its number and how many secrets
    /// were removed from it.
    pub fn add(&self, new: &New) -> Result<(i64, usize)> {
        let mut removed = 0;
        let mut clean = |s: &str| {
            let (text, n) = remove_secrets(s);
            removed += n;
            text
        };
        let [prompt, wrong, right, why] =
            [&new.prompt, &new.wrong, &new.right, &new.why].map(|s| clean(s));
        check(&prompt, &wrong, &right)?;
        self.0.execute(
            "INSERT INTO corrections
                 (created, status, model, language, family, prompt, wrong, right_, why, source, command)
             VALUES (?1, 'waiting', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                now()?,
                new.model,
                new.language,
                new.family,
                prompt,
                wrong,
                right,
                why,
                new.source,
                new.command
            ],
        )?;
        Ok((self.0.last_insert_rowid(), removed))
    }

    pub fn list(&self) -> Result<Vec<Correction>> {
        self.select("ORDER BY id")
    }

    /// Only these may ever reach a trainer.
    pub fn for_training(&self) -> Result<Vec<Correction>> {
        self.select("WHERE status = 'approved' AND may_train = 1 ORDER BY id")
    }

    fn select(&self, rest: &str) -> Result<Vec<Correction>> {
        let mut q = self
            .0
            .prepare(&format!("SELECT {FIELDS} FROM corrections {rest}"))?;
        let rows = q.query_map([], read)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn get(&self, id: i64) -> Result<Correction> {
        self.0
            .query_row(
                &format!("SELECT {FIELDS} FROM corrections WHERE id = ?1"),
                [id],
                read,
            )
            .optional()?
            .with_context(|| format!("there is no correction {id}"))
    }

    pub fn last(&self) -> Result<Correction> {
        self.select("ORDER BY id DESC LIMIT 1")?
            .pop()
            .context("no corrections saved yet")
    }

    /// Approve after review. Training needs its own yes.
    pub fn approve(&self, id: i64, may_train: bool) -> Result<()> {
        self.change(id, "status = 'approved', may_train = ?2", may_train)
    }

    pub fn reject(&self, id: i64) -> Result<()> {
        self.change(id, "status = 'rejected', may_train = ?2", false)
    }

    /// Replace the right answer. It must be reviewed again afterwards.
    pub fn edit(&self, id: i64, right: &str) -> Result<usize> {
        let old = self.get(id)?;
        let (right, removed) = remove_secrets(right);
        check(&old.prompt, &old.wrong, &right)?;
        self.0.execute(
            "UPDATE corrections SET right_ = ?2, status = 'waiting', may_train = 0 WHERE id = ?1",
            params![id, right],
        )?;
        Ok(removed)
    }

    fn change(&self, id: i64, set: &str, may_train: bool) -> Result<()> {
        let sql = format!("UPDATE corrections SET {set} WHERE id = ?1");
        let n = self.0.execute(&sql, params![id, may_train])?;
        ensure!(n == 1, "there is no correction {id}");
        Ok(())
    }

    /// Erase a correction. Returns the training runs that had already used it:
    /// those versions still carry its influence until retrained.
    pub fn forget(&self, id: i64) -> Result<Vec<String>> {
        let n = self
            .0
            .execute("DELETE FROM corrections WHERE id = ?1", [id])?;
        ensure!(n == 1, "there is no correction {id}");
        self.runs_using(id)
    }

    pub fn runs_using(&self, id: i64) -> Result<Vec<String>> {
        let mut q = self
            .0
            .prepare("SELECT run FROM used WHERE correction = ?1 ORDER BY run")?;
        let runs = q.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(runs)
    }

    /// What the runs that `of` chooses have learned from: the corrections that
    /// are still here, and how many of them were forgotten since.
    pub fn learned(&self, of: impl Fn(&str) -> bool) -> Result<(Vec<Correction>, usize)> {
        let mut q = self.0.prepare("SELECT correction, run FROM used")?;
        let used = q
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let ids: std::collections::BTreeSet<i64> = used
            .into_iter()
            .filter(|(_, run)| of(run))
            .map(|(id, _)| id)
            .collect();
        let mut here = self.list()?;
        here.retain(|c| ids.contains(&c.id));
        let gone = ids.len() - here.len();
        Ok((here, gone))
    }

    /// Note which corrections a run is about to use, checking permission again
    /// at that moment.
    pub fn record_use(&mut self, run: &str, ids: &[i64]) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for id in ids {
            let allowed = tx
                .query_row(
                    "SELECT may_train FROM corrections WHERE id = ?1 AND status = 'approved'",
                    [id],
                    |r| r.get::<_, bool>(0),
                )
                .optional()?;
            if allowed != Some(true) {
                bail!("correction {id} is not allowed for training");
            }
            tx.execute(
                "INSERT OR IGNORE INTO used VALUES (?1, ?2)",
                params![id, run],
            )?;
        }
        Ok(tx.commit()?)
    }
}

fn check(prompt: &str, wrong: &str, right: &str) -> Result<()> {
    ensure!(!prompt.trim().is_empty(), "the question is empty");
    ensure!(!right.trim().is_empty(), "the corrected answer is empty");
    ensure!(
        squash(wrong) != squash(right),
        "the corrected answer is the same as the wrong one"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    pub(crate) struct Home(pub PathBuf);
    impl Home {
        pub fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("learn-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            Self(p)
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample(right: &str) -> New {
        New {
            prompt: "What is 2 + 2?".into(),
            wrong: "5".into(),
            right: right.into(),
            ..New::default()
        }
    }

    #[test]
    fn only_approved_and_allowed_corrections_train() {
        let home = Home::new("consent");
        let mut c = Corrections::open(&home.0).unwrap();
        let ids: Vec<i64> = (0..4)
            .map(|i| c.add(&sample(&format!("four {i}"))).unwrap().0)
            .collect();
        c.approve(ids[0], true).unwrap();
        c.approve(ids[1], false).unwrap();
        c.reject(ids[2]).unwrap();
        let allowed = |c: &Corrections| -> Vec<i64> {
            c.for_training().unwrap().iter().map(|x| x.id).collect()
        };
        assert_eq!(allowed(&c), [ids[0]]);
        for id in &ids[1..] {
            assert!(c.record_use("run", &[ids[0], *id]).is_err());
        }
        assert!(
            c.runs_using(ids[0]).unwrap().is_empty(),
            "a refused run left a trace"
        );
        c.record_use("run", &[ids[0]]).unwrap();
        assert!(c.learned(|run| run == "other").unwrap().0.is_empty());
        assert_eq!(c.learned(|run| run == "run").unwrap().0[0].id, ids[0]);
        // Taking permission back works at once, also after reopening.
        c.approve(ids[0], false).unwrap();
        let c = Corrections::open(&home.0).unwrap();
        assert!(allowed(&c).is_empty());
        assert_eq!(c.runs_using(ids[0]).unwrap(), ["run"]);
    }

    #[test]
    fn editing_requires_a_new_review() {
        let home = Home::new("edit");
        let c = Corrections::open(&home.0).unwrap();
        let (id, _) = c.add(&sample("4")).unwrap();
        c.approve(id, true).unwrap();
        c.edit(id, "four").unwrap();
        let now = c.get(id).unwrap();
        assert_eq!(
            (now.right.as_str(), now.status.as_str(), now.may_train),
            ("four", "waiting", false)
        );
        assert!(c.edit(id, " 5 ").is_err());
        assert!(c.add(&sample("5")).is_err());
        assert!(c.add(&sample(" ")).is_err());
        assert!(c.reject(99).is_err() && c.forget(99).is_err());
    }

    #[test]
    fn forgetting_erases_the_text_and_names_affected_runs() {
        let home = Home::new("forget");
        let mut c = Corrections::open(&home.0).unwrap();
        let text = "a very recognisable private sentence";
        let (id, _) = c.add(&sample(&text.repeat(300))).unwrap();
        c.approve(id, true).unwrap();
        c.record_use("night-1", &[id]).unwrap();
        let on_disk = || {
            let raw = fs::read(home.0.join("corrections.db")).unwrap();
            raw.windows(text.len()).any(|w| w == text.as_bytes())
        };
        assert!(on_disk());
        assert_eq!(c.forget(id).unwrap(), ["night-1"]);
        assert!(!on_disk());
        assert!(c.get(id).is_err());
        // Numbers are never reused, so old notes cannot point at new text.
        assert!(c.add(&sample("4")).unwrap().0 > id);
    }

    #[test]
    fn secrets_never_reach_the_disk() {
        let home = Home::new("secret");
        let c = Corrections::open(&home.0).unwrap();
        let (id, removed) = c.add(&sample("password = \"hunter2222\"")).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(c.edit(id, "secret = 'hunter2222'").unwrap(), 1);
        let raw = fs::read(home.0.join("corrections.db")).unwrap();
        assert!(!raw.windows(10).any(|w| w == b"hunter2222"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(home.0.join("corrections.db"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0, "other users can read corrections");
        }
    }

    #[test]
    fn older_databases_are_upgraded_and_newer_ones_refused() {
        let home = Home::new("upgrade");
        fs::create_dir_all(&home.0).unwrap();
        let file = home.0.join("t.db");
        let old = ["CREATE TABLE t (a TEXT); INSERT INTO t VALUES ('kept');"];
        let new = [
            old[0],
            "ALTER TABLE t ADD COLUMN b TEXT NOT NULL DEFAULT 'x';",
        ];
        drop(open_private(&file, &old).unwrap());
        for _ in 0..2 {
            let db = open_private(&file, &new).unwrap();
            let row: (String, String) = db
                .query_row("SELECT a, b FROM t", [], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap();
            assert_eq!(row, ("kept".into(), "x".into()));
        }
        assert!(open_private(&file, &old).is_err());
    }
}

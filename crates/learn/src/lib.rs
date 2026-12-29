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
    /// Only this worker learns from it; empty for all of them
    #[serde(skip_serializing_if = "String::is_empty")]
    pub worker: String,
    /// The file of examples it came from, if it did
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file: String,
    /// Kept out of training, to see what was learned beyond the examples
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub aside: bool,
}

/// A file of examples that one worker learns from
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct File {
    pub worker: String,
    pub file: String,
    pub examples: usize,
    /// How many of them are kept out of training
    pub aside: usize,
}

/// What became of the examples in a file
#[derive(Serialize, Debug, Clone, Default, PartialEq)]
pub struct Added {
    pub added: usize,
    pub aside: usize,
    /// Were already there
    pub known: usize,
    pub secrets_removed: usize,
}

/// One in so many examples is kept out of training, from this many on
const ASIDE: usize = 10;
const ENOUGH: usize = 20;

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
     source, command, worker, file, aside";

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
        worker: r.get(13)?,
        file: r.get(14)?,
        aside: r.get(15)?,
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
                "ALTER TABLE corrections ADD COLUMN worker TEXT NOT NULL DEFAULT '';
               ALTER TABLE corrections ADD COLUMN file TEXT NOT NULL DEFAULT '';
               ALTER TABLE corrections ADD COLUMN aside INTEGER NOT NULL DEFAULT 0;",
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

    /// Only these may ever reach the trainer of this worker: what all may learn
    /// from, and its own examples. Without a name, only the former.
    pub fn for_training(&self, worker: &str) -> Result<Vec<Correction>> {
        self.select_for(
            "WHERE status = 'approved' AND may_train = 1 AND aside = 0
                 AND worker IN ('', ?1) ORDER BY id",
            [worker],
        )
    }

    /// Examples of this worker that are kept out of its training.
    pub fn aside(&self, worker: &str) -> Result<Vec<Correction>> {
        self.select_for("WHERE aside = 1 AND worker = ?1 ORDER BY id", [worker])
    }

    fn select(&self, rest: &str) -> Result<Vec<Correction>> {
        self.select_for(rest, [])
    }

    fn select_for(&self, rest: &str, with: impl rusqlite::Params) -> Result<Vec<Correction>> {
        let mut q = self
            .0
            .prepare(&format!("SELECT {FIELDS} FROM corrections {rest}"))?;
        let rows = q.query_map(with, read)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Save examples, as questions and right answers, that one worker may learn
    /// from. The person allowed this by handing them in. All or none are saved.
    pub fn add_examples(
        &mut self,
        worker: &str,
        file: &str,
        all: &[(String, String)],
    ) -> Result<Added> {
        ensure!(
            !worker.is_empty() && !file.is_empty(),
            "say which worker learns from which file"
        );
        let now = now()?;
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut done = Added::default();
        let mut new = Vec::new();
        for (question, right) in all {
            let ((question, a), (right, b)) = (remove_secrets(question), remove_secrets(right));
            check(&question, "", &right)?;
            let known = tx
                .query_row(
                    "SELECT 1 FROM corrections WHERE worker = ?1 AND prompt = ?2 AND right_ = ?3",
                    params![worker, question, right],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if known || new.contains(&(question.clone(), right.clone())) {
                done.known += 1;
                continue;
            }
            done.secrets_removed += a + b;
            new.push((question, right));
        }
        for (i, (question, right)) in new.iter().enumerate() {
            let aside = new.len() >= ENOUGH && i % ASIDE == ASIDE - 1;
            tx.execute(
                "INSERT INTO corrections (created, status, may_train, model, language, family,
                     prompt, wrong, right_, why, worker, file, aside)
                 VALUES (?1, 'approved', ?2, '', '', 'examples', ?3, '', ?4, '', ?5, ?6, ?7)",
                params![now, !aside, question, right, worker, file, aside],
            )?;
            done.added += 1;
            done.aside += usize::from(aside);
        }
        tx.commit()?;
        Ok(done)
    }

    pub fn files(&self) -> Result<Vec<File>> {
        let mut q = self.0.prepare(
            "SELECT worker, file, COUNT(*), SUM(aside) FROM corrections WHERE file <> ''
             GROUP BY worker, file ORDER BY MIN(id)",
        )?;
        let rows = q.query_map([], |r| {
            Ok(File {
                worker: r.get(0)?,
                file: r.get(1)?,
                examples: r.get::<_, i64>(2)? as usize,
                aside: r.get::<_, i64>(3)? as usize,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Erase all examples of a file. Returns how many there were, and the
    /// training runs that had used them.
    pub fn forget_file(&self, worker: &str, file: &str) -> Result<(usize, Vec<String>)> {
        let with = [worker, file];
        let runs = {
            let mut q = self.0.prepare(
                "SELECT DISTINCT run FROM used JOIN corrections ON id = correction
                 WHERE worker = ?1 AND file = ?2 ORDER BY run",
            )?;
            q.query_map(with, |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?
        };
        let n = self.0.execute(
            "DELETE FROM corrections WHERE worker = ?1 AND file = ?2 AND file <> ''",
            with,
        )?;
        ensure!(n > 0, "{worker} has no examples from {file:?}");
        Ok((n, runs))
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
    fn examples_belong_to_one_worker_and_some_stay_unseen() {
        let home = Home::new("examples");
        let mut c = Corrections::open(&home.0).unwrap();
        let shared = c.add(&sample("4")).unwrap().0;
        c.approve(shared, true).unwrap();
        let all: Vec<_> = (0..40)
            .map(|i| (format!("question {i}"), format!("answer {i}")))
            .collect();
        let done = c.add_examples("a", "x.csv", &all).unwrap();
        assert_eq!((done.added, done.aside, done.known), (40, 4, 0));
        assert_eq!(c.add_examples("a", "x.csv", &all).unwrap().known, 40);
        // Few are all needed for learning.
        assert_eq!(c.add_examples("b", "y.csv", &all[..5]).unwrap().aside, 0);
        assert_eq!(c.for_training("a").unwrap().len(), 37);
        assert_eq!(c.for_training("b").unwrap().len(), 6);
        assert_eq!(c.for_training("").unwrap().len(), 1);
        assert_eq!(c.for_training("other").unwrap().len(), 1);
        let aside = c.aside("a").unwrap();
        assert_eq!(aside.len(), 4);
        assert!(c.record_use("run", &[aside[0].id]).is_err());
        let used = c.for_training("a").unwrap()[1].id;
        c.record_use("run", &[used]).unwrap();
        assert_eq!(c.files().unwrap().len(), 2);
        let (n, runs) = c.forget_file("a", "x.csv").unwrap();
        assert_eq!((n, runs), (40, vec!["run".to_string()]));
        assert!(c.forget_file("a", "").is_err());
        assert_eq!(c.list().unwrap().len(), 6);
        // An empty answer refuses the whole file.
        let bad = [all[0].clone(), ("q".into(), " ".into())];
        assert!(c.add_examples("a", "z", &bad).is_err());
        assert!(c.for_training("a").unwrap().len() == 1);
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
            c.for_training("").unwrap().iter().map(|x| x.id).collect()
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

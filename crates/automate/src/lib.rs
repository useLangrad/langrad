//! Workflows: something starts them, conditions are compared, actions follow.
//!
//! Whatever has an effect outside of Langrad's own folder is never done by a
//! workflow. It only becomes a proposal with its exact content, which a person
//! approves or not. Approving needs [`Automations::approve`], and neither a
//! workflow nor anything that runs in one can reach that.
//!
//! A program that is running calls these, about once a minute:
//! 1. [`Automations::plan`] notes which occurrences are due,
//! 2. [`Automations::run_next`] runs them, one at a time,
//! 3. [`Automations::deliver_next`] carries out what was approved.
//!
//! Several programs may do so at once. Each occurrence has a name that is
//! unique for its workflow, and is noted in the same step that moves the
//! schedule on, so it becomes one run, whoever comes first.

mod proposal;
mod run;
mod schedule;
#[cfg(test)]
mod tests;
mod webhook;
mod workflow;

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub use proposal::{Deliver, Failure, Outgoing, Proposal};
pub use run::{Ask, Planned, Run};
pub use schedule::{Day, Due, Every, MOST_LATE, Occurrence, Schedule};
pub use webhook::{REFUSED, Received, WINDOW, is_trouble, sign};
pub use workflow::{Action, Compare, Condition, Missed, Retry, Trigger, Workflow};

/// Stands in for whatever is not connected yet.
pub struct NotSetUp;

const MOST_WORKFLOWS: i64 = 200;
/// Runs of one workflow that may wait at the same time
const MOST_WAITING: i64 = 100;
const BIGGEST_INPUT: usize = 256 << 10;
/// An occurrence this little late was not missed
const ON_TIME: i64 = 5 * 60;

pub struct Automations {
    db: Connection,
    home: PathBuf,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Saved {
    pub id: i64,
    /// Grows with each change
    pub revision: i64,
    pub paused: bool,
    pub created: i64,
    pub workflow: Workflow,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Connector {
    pub name: String,
    /// Such as telegram or discord
    pub kind: String,
    pub connected: i64,
    pub revoked: Option<i64>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Line {
    pub time: i64,
    pub run: Option<i64>,
    pub text: String,
}

const TABLES: &str = "
CREATE TABLE workflows (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    revision INTEGER NOT NULL,
    paused INTEGER NOT NULL DEFAULT 0,
    created INTEGER NOT NULL,
    spec TEXT NOT NULL,
    -- occurrences up to this moment are dealt with
    planned INTEGER NOT NULL,
    -- for webhooks
    secret TEXT NOT NULL
);
CREATE TABLE runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    workflow INTEGER NOT NULL REFERENCES workflows (id) ON DELETE CASCADE,
    occurrence TEXT NOT NULL,
    -- the workflow as it was then, so a later change does not reach this run
    revision INTEGER NOT NULL,
    spec TEXT NOT NULL,
    input TEXT NOT NULL,
    created INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'waiting' CHECK
        (state IN ('waiting', 'running', 'done', 'not met', 'failed', 'cancelled')),
    attempt INTEGER NOT NULL DEFAULT 0,
    -- changes each time a program takes the run
    claim INTEGER NOT NULL DEFAULT 0,
    -- when to try, or until when the program that runs it may take
    at INTEGER NOT NULL,
    steps INTEGER NOT NULL DEFAULT 0,
    answer TEXT,
    finished INTEGER,
    problem TEXT NOT NULL DEFAULT '',
    UNIQUE (workflow, occurrence)
);
CREATE INDEX runs_by_state ON runs (state, at);
CREATE TABLE connectors (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    connected INTEGER NOT NULL,
    revoked INTEGER
);
CREATE UNIQUE INDEX one_connected ON connectors (name) WHERE revoked IS NULL;
CREATE TABLE proposals (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run INTEGER NOT NULL REFERENCES runs (id) ON DELETE CASCADE,
    step INTEGER NOT NULL,
    -- 0, and one more each time a person asks for it again
    again INTEGER NOT NULL DEFAULT 0,
    connector INTEGER REFERENCES connectors (id),
    content TEXT NOT NULL,
    digest TEXT NOT NULL,
    created INTEGER NOT NULL,
    expires INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'approved', 'rejected',
        'expired', 'withdrawn', 'sending', 'sent', 'failed', 'unknown')),
    attempt INTEGER NOT NULL DEFAULT 0,
    at INTEGER NOT NULL DEFAULT 0,
    -- the code of the approval, valid for this digest only
    approval TEXT NOT NULL DEFAULT '',
    result TEXT NOT NULL DEFAULT '',
    UNIQUE (run, step, again)
);
CREATE INDEX proposals_by_state ON proposals (state, at);
CREATE TABLE log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    workflow INTEGER NOT NULL REFERENCES workflows (id) ON DELETE CASCADE,
    run INTEGER REFERENCES runs (id) ON DELETE CASCADE,
    time INTEGER NOT NULL,
    text TEXT NOT NULL
);
CREATE INDEX log_of_workflow ON log (workflow, id);
CREATE INDEX log_of_run ON log (run);
";

fn log(db: &Connection, workflow: i64, run: Option<i64>, now: i64, text: &str) -> Result<()> {
    db.execute(
        "INSERT INTO log (workflow, run, time, text) VALUES (?1, ?2, ?3, ?4)",
        params![workflow, run, now, text],
    )?;
    Ok(())
}

fn saved(r: &Row) -> rusqlite::Result<(Saved, String)> {
    let spec: String = r.get(4)?;
    let workflow = serde_json::from_str(&spec).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, e.into())
    })?;
    let saved = Saved {
        id: r.get(0)?,
        revision: r.get(1)?,
        paused: r.get(2)?,
        created: r.get(3)?,
        workflow,
    };
    Ok((saved, spec))
}

const SAVED: &str = "SELECT id, revision, paused, created, spec FROM workflows";

fn find(db: &Connection, id: i64) -> Result<(Saved, String)> {
    db.query_row(&format!("{SAVED} WHERE id = ?1"), [id], saved)
        .optional()?
        .with_context(|| format!("there is no workflow {id}"))
}

fn active(db: &Connection, id: i64) -> Result<(Saved, String)> {
    let found = find(db, id)?;
    ensure!(!found.0.paused, "this workflow is paused; resume it first");
    Ok(found)
}

fn is_full(db: &Connection, id: i64) -> Result<bool> {
    let waiting: i64 = db.query_row(
        "SELECT COUNT(*) FROM runs WHERE workflow = ?1 AND state = 'waiting'",
        [id],
        |r| r.get(0),
    )?;
    Ok(waiting >= MOST_WAITING)
}

/// Note a run for this occurrence, or return the one noted before.
fn note_run(
    tx: &Transaction,
    (saved, spec): &(Saved, String),
    occurrence: &str,
    input: &Value,
    now: i64,
) -> Result<(i64, bool)> {
    let input = input.to_string();
    let known: Option<(i64, String)> = tx
        .query_row(
            "SELECT id, input FROM runs WHERE workflow = ?1 AND occurrence = ?2",
            params![saved.id, occurrence],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((run, before)) = known {
        ensure!(
            before == input,
            "this was already started with different contents; use another name for a new start"
        );
        return Ok((run, false));
    }
    ensure!(
        input.len() <= BIGGEST_INPUT,
        "what started the workflow is too big"
    );
    ensure!(
        !is_full(tx, saved.id)?,
        "{MOST_WAITING} runs of this workflow are waiting already; try again later"
    );
    tx.execute(
        "INSERT INTO runs (workflow, occurrence, revision, spec, input, created, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        params![saved.id, occurrence, saved.revision, spec, input, now],
    )?;
    Ok((tx.last_insert_rowid(), true))
}

fn new_secret() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)
        .map_err(|e| anyhow::anyhow!("this computer gave no random bytes: {e}"))?;
    Ok(hex::encode(bytes))
}

impl Automations {
    pub fn open(home: &Path) -> Result<Self> {
        Ok(Self {
            db: learn::open_private(&home.join("automate.db"), &[TABLES])?,
            home: home.into(),
        })
    }

    fn tx(&mut self) -> Result<Transaction<'_>> {
        Ok(self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?)
    }

    pub fn add(&mut self, workflow: &Workflow, now: i64) -> Result<i64> {
        workflow.check()?;
        let secret = new_secret()?;
        let tx = self.tx()?;
        let count: i64 = tx.query_row("SELECT COUNT(*) FROM workflows", [], |r| r.get(0))?;
        ensure!(
            count < MOST_WORKFLOWS,
            "there are {MOST_WORKFLOWS} workflows already; remove one first"
        );
        tx.execute(
            "INSERT INTO workflows (revision, created, spec, planned, secret)
             VALUES (1, ?1, ?2, ?1, ?3)",
            params![now, serde_json::to_string(workflow)?, secret],
        )?;
        let id = tx.last_insert_rowid();
        log(&tx, id, None, now, "made")?;
        tx.commit()?;
        Ok(id)
    }

    /// Replace a workflow. `revision` is the one the person was looking at.
    /// Runs that were noted before still use the old one.
    pub fn change(&mut self, id: i64, revision: i64, workflow: &Workflow, now: i64) -> Result<i64> {
        workflow.check()?;
        let tx = self.tx()?;
        let (old, _) = find(&tx, id)?;
        ensure!(
            old.revision == revision,
            "this workflow was changed meanwhile; look at it again first"
        );
        let new_trigger = old.workflow.trigger != workflow.trigger;
        tx.execute(
            "UPDATE workflows SET revision = revision + 1, spec = ?2,
             planned = CASE WHEN ?3 THEN ?4 ELSE planned END WHERE id = ?1",
            params![id, serde_json::to_string(workflow)?, new_trigger, now],
        )?;
        log(
            &tx,
            id,
            None,
            now,
            &format!("changed to revision {}", revision + 1),
        )?;
        tx.commit()?;
        Ok(revision + 1)
    }

    /// Remove a workflow with its history. Files it wrote stay.
    pub fn remove(&mut self, id: i64) -> Result<()> {
        let tx = self.tx()?;
        find(&tx, id)?;
        let sending: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM proposals JOIN runs ON runs.id = run
             WHERE workflow = ?1 AND proposals.state = 'sending')",
            [id],
            |r| r.get(0),
        )?;
        ensure!(
            !sending,
            "something of this workflow is being sent right now; try again in a moment"
        );
        tx.execute("DELETE FROM workflows WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn get(&self, id: i64) -> Result<Saved> {
        Ok(find(&self.db, id)?.0)
    }

    pub fn list(&self) -> Result<Vec<Saved>> {
        let mut q = self.db.prepare(&format!("{SAVED} ORDER BY id"))?;
        let all = q.query_map([], |r| Ok(saved(r)?.0))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    /// Nothing starts and nothing is sent until it is resumed. A run that is
    /// at work stops before its next action and waits.
    pub fn pause(&mut self, id: i64, now: i64) -> Result<()> {
        let tx = self.tx()?;
        if !find(&tx, id)?.0.paused {
            tx.execute("UPDATE workflows SET paused = 1 WHERE id = ?1", [id])?;
            log(&tx, id, None, now, "paused")?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn pause_all(&mut self, now: i64) -> Result<()> {
        let tx = self.tx()?;
        tx.execute(
            "INSERT INTO log (workflow, time, text)
             SELECT id, ?1, 'paused' FROM workflows WHERE paused = 0",
            [now],
        )?;
        tx.execute("UPDATE workflows SET paused = 1", [])?;
        tx.commit()?;
        Ok(())
    }

    /// Occurrences during the pause are left out, not caught up on.
    pub fn resume(&mut self, id: i64, now: i64) -> Result<()> {
        let tx = self.tx()?;
        if find(&tx, id)?.0.paused {
            tx.execute(
                "UPDATE workflows SET paused = 0, planned = ?2 WHERE id = ?1",
                [id, now],
            )?;
            log(&tx, id, None, now, "resumed")?;
        }
        tx.commit()?;
        Ok(())
    }

    /// When a workflow will start by itself next.
    pub fn next(&self, id: i64, now: i64) -> Result<Option<Occurrence>> {
        let saved = self.get(id)?;
        match &saved.workflow.trigger {
            Trigger::Schedule(s) if !saved.paused => s.next(now),
            _ => Ok(None),
        }
    }

    /// Start a workflow by hand. The same `key` starts it only once, so a
    /// repeated click or request does no harm.
    pub fn start(&mut self, id: i64, key: &str, input: &Value, now: i64) -> Result<i64> {
        workflow::check_name("the name of this start", key)?;
        ensure!(input.is_object(), "give the fields as a JSON object");
        let tx = self.tx()?;
        let saved = active(&tx, id)?;
        let (run, _) = note_run(&tx, &saved, &format!("manual:{key}"), input, now)?;
        tx.commit()?;
        Ok(run)
    }

    /// Note what is due, and tidy up after time ran out or a program was
    /// stopped. Returns the new runs.
    pub fn plan(&mut self, now: i64) -> Result<Vec<i64>> {
        self.expire(now)?;
        self.recover_runs(now)?;
        let mut new = Vec::new();
        for saved in self.list()? {
            if !saved.paused && matches!(saved.workflow.trigger, Trigger::Schedule(_)) {
                new.extend(self.plan_one(saved.id, now)?);
            }
        }
        Ok(new)
    }

    fn plan_one(&mut self, id: i64, now: i64) -> Result<Vec<i64>> {
        let tx = self.tx()?;
        // It may have changed since it was listed.
        let Ok(found) = active(&tx, id) else {
            return Ok(Vec::new());
        };
        let Trigger::Schedule(schedule) = &found.0.workflow.trigger else {
            return Ok(Vec::new());
        };
        let planned: i64 =
            tx.query_row("SELECT planned FROM workflows WHERE id = ?1", [id], |r| {
                r.get(0)
            })?;
        if now <= planned {
            return Ok(Vec::new());
        }
        let due = schedule.due(planned, now)?;
        let late = |o: &&Occurrence| o.due < now - ON_TIME;
        let missed = due.newest.iter().filter(late).count();
        let on_time = due.newest.len() - missed;
        // If something is on time, it is the last one, and nothing is caught up.
        let wanted = match found.0.workflow.missed {
            Missed::Skip => on_time,
            Missed::Last => on_time.max(1),
            Missed::Most(n) => on_time.max(n),
        };
        let mut new = Vec::new();
        let mut left_out = due.count;
        let start = due.newest.len().saturating_sub(wanted);
        for o in &due.newest[start..] {
            if is_full(&tx, id)? {
                break;
            }
            left_out -= 1;
            let input = json!({"occurrence": o.name, "due": o.due});
            let (run, is_new) = note_run(&tx, &found, &o.name, &input, now)?;
            if is_new {
                new.push(run);
            }
        }
        if left_out > 0 {
            let text =
                format!("{left_out} occurrences were left out: missed, or too many runs waiting");
            log(&tx, id, None, now, &text)?;
        }
        tx.execute("UPDATE workflows SET planned = ?2 WHERE id = ?1", [id, now])?;
        tx.commit()?;
        Ok(new)
    }

    /// Name a service that messages may go to. Its password or key is not kept
    /// here; whatever delivers has to have it.
    pub fn connect(&mut self, name: &str, kind: &str, now: i64) -> Result<()> {
        workflow::check_name("the name of the connector", name)?;
        workflow::check_name("the kind of the connector", kind)?;
        let n = self.db.execute(
            "INSERT OR IGNORE INTO connectors (name, kind, connected) VALUES (?1, ?2, ?3)",
            params![name, kind, now],
        )?;
        ensure!(n == 1, "{name} is already connected");
        Ok(())
    }

    /// Nothing more goes there. Proposals for it are withdrawn, even approved
    /// ones, and stay so if it is connected again. What is being sent at this
    /// moment cannot be stopped. Returns how many were withdrawn.
    pub fn revoke(&mut self, name: &str, now: i64) -> Result<usize> {
        let tx = self.tx()?;
        let id: Option<i64> = tx
            .query_row(
                "SELECT id FROM connectors WHERE name = ?1 AND revoked IS NULL",
                [name],
                |r| r.get(0),
            )
            .optional()?;
        let id = id.with_context(|| format!("{name} is not connected"))?;
        tx.execute(
            "UPDATE connectors SET revoked = ?2 WHERE id = ?1",
            [id, now],
        )?;
        let n = tx.execute(
            "UPDATE proposals SET state = 'withdrawn', result = 'the connector was revoked'
             WHERE connector = ?1 AND state IN ('waiting', 'approved')",
            [id],
        )?;
        tx.commit()?;
        Ok(n)
    }

    /// For when an older copy of this database was put back. It does not know
    /// what was sent, paused or revoked since. So everything is paused, open
    /// runs end, connectors are revoked, and nothing approved is sent. What
    /// was being sent has an unknown outcome.
    pub fn after_restore(&mut self, now: i64) -> Result<()> {
        let tx = self.tx()?;
        tx.execute(
            "INSERT INTO log (workflow, time, text)
             SELECT id, ?1, 'paused, because an older copy of the data was put back'
             FROM workflows",
            [now],
        )?;
        tx.execute("UPDATE workflows SET paused = 1", [])?;
        tx.execute(
            "UPDATE runs SET state = 'cancelled', finished = ?1, claim = claim + 1
             WHERE state IN ('waiting', 'running')",
            [now],
        )?;
        tx.execute(
            "UPDATE proposals SET result = 'an older copy of the data was put back',
             state = CASE state WHEN 'sending' THEN 'unknown' ELSE 'withdrawn' END
             WHERE state IN ('waiting', 'approved', 'sending')",
            [],
        )?;
        tx.execute(
            "UPDATE connectors SET revoked = ?1 WHERE revoked IS NULL",
            [now],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn connectors(&self) -> Result<Vec<Connector>> {
        let mut q = self
            .db
            .prepare("SELECT name, kind, connected, revoked FROM connectors ORDER BY id")?;
        let all = q.query_map([], |r| {
            Ok(Connector {
                name: r.get(0)?,
                kind: r.get(1)?,
                connected: r.get(2)?,
                revoked: r.get(3)?,
            })
        })?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    /// What happened to a workflow, newest first.
    pub fn log(&self, id: i64, most: u32) -> Result<Vec<Line>> {
        find(&self.db, id)?;
        let mut q = self.db.prepare(
            "SELECT time, run, text FROM log WHERE workflow = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let all = q.query_map(params![id, most], |r| {
            Ok(Line {
                time: r.get(0)?,
                run: r.get(1)?,
                text: r.get(2)?,
            })
        })?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }
}

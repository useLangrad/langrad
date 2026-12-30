//! The runs, kept in one private file, so that a stopped program continues
//! where it was. Every change is one transaction, moves a step only along the
//! allowed ways, and fails if someone else changed the step in between.

use crate::{
    Budget, Output, Role,
    plan::{self, Crew, MOST_OF_ANYTHING, Planned, Refusal, Room, cut, write_names},
};
use anyhow::{Context, Result, bail, ensure};
use learn::{open_private, remove_secrets};
use policy::{Action, approval};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::Path};

/// Seconds a step stays with an engine that no longer says it is alive
pub const LEASE: i64 = 30;
pub const MOST_AT_ONCE: u32 = 4;
pub const MOST_OUTPUT_BYTES: usize = 256 * 1024;
/// Times a manager may try to write a plan
pub const MOST_PLANS: u32 = 3;
const MOST_NOTE: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    /// Given to an engine, which has not begun yet
    Leased,
    Executing,
    Verifying,
    WaitingForApproval,
    Completed,
    Failed,
    Cancelled,
    TimedOut,
}

use State::*;

impl State {
    pub fn is_final(self) -> bool {
        matches!(self, Completed | Failed | Cancelled | TimedOut)
    }

    fn is_active(self) -> bool {
        matches!(self, Leased | Executing | Verifying)
    }

    /// The only ways a step can go.
    fn step_may_become(self, to: State) -> bool {
        match (self, to) {
            (from, Failed | Cancelled | TimedOut) => !from.is_final(),
            (Queued, Leased)
            | (Leased, Executing)
            | (Executing, Verifying)
            | (Verifying, WaitingForApproval | Completed)
            // An approved action, carried out
            | (WaitingForApproval, Executing)
            | (Executing, Completed) => true,
            // Another attempt
            (from, Queued) => from.is_active(),
            _ => false,
        }
    }

    fn run_may_become(self, to: State) -> bool {
        match (self, to) {
            (from, Failed | Cancelled | TimedOut) => !from.is_final(),
            (Queued | WaitingForApproval, Executing)
            | (Executing, WaitingForApproval | Completed) => true,
            _ => false,
        }
    }
}

/// What may leave this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Privacy {
    LocalOnly,
    AskFirst,
    Hybrid,
}

/// What the user asks for.
#[derive(Debug, Clone)]
pub struct NewRun {
    pub goal: String,
    /// Who the run acts for
    pub actor: String,
    pub workspace: String,
    pub privacy: Privacy,
    pub allowed: Vec<Action>,
    pub budget: Budget,
    pub deadline: i64,
    /// Steps at the same moment; 1 unless the computer is strong
    pub at_once: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Run {
    pub id: String,
    pub goal: String,
    pub actor: String,
    pub workspace: String,
    pub privacy: Privacy,
    #[serde(serialize_with = "write_names")]
    pub allowed: Vec<Action>,
    pub budget: Budget,
    pub deadline: i64,
    pub at_once: u32,
    pub state: State,
    pub paused: bool,
    pub created: i64,
    /// Plans asked for so far
    pub plans: u32,
    /// Used for planning alone; `Store::used` has everything
    pub planning: Budget,
    pub version: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub id: String,
    pub parent: Option<String>,
    pub role: Role,
    pub worker: String,
    pub goal: String,
    pub needs: Vec<String>,
    #[serde(serialize_with = "write_names")]
    pub allowed: Vec<Action>,
    pub budget: Budget,
    pub deadline: i64,
    pub most_attempts: u32,
    /// The name of an action, and what it is done to
    pub then: Option<(String, String)>,
    pub may_split: bool,
    pub state: State,
    pub attempt: u32,
    pub complaint: Option<String>,
    pub output: Option<String>,
    /// Size and SHA-256 of the output
    pub manifest: Option<Manifest>,
    pub approval: Option<String>,
    pub used: Budget,
    /// Set aside for the attempt that is going on
    pub given: Budget,
    pub version: i64,
    #[serde(skip)]
    owner: Option<String>,
    #[serde(skip)]
    lease: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub step: String,
    pub bytes: usize,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Attempt {
    pub step: String,
    pub attempt: u32,
    pub worker: String,
    /// Exactly which outputs it read
    pub inputs: Vec<Manifest>,
    pub started: i64,
    pub ended: Option<i64>,
    pub result: String,
    pub used: Budget,
}

/// A question to the user. `subject` is everything the answer is about.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Approval {
    pub id: String,
    pub run: String,
    pub step: String,
    pub action: String,
    pub subject: String,
    pub expires: i64,
    /// waiting, given, used, refused or expired
    pub state: String,
    #[serde(skip)]
    pub(crate) code: String,
}

/// Something the window can show.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    pub id: i64,
    pub time: i64,
    pub step: Option<String>,
    /// A state, or paused, resumed, planned, refused, approved, acted
    pub what: String,
    pub attempt: u32,
    /// Of the step, or of the whole run if there is no step
    pub used: Budget,
    pub note: String,
}

/// How an attempt ended.
#[derive(Debug)]
pub(crate) enum End {
    Passed(String),
    /// The worker proposes smaller steps
    Split(String),
    Failed(String),
    Acted,
    NotActed(String),
}

/// A step given to this engine for one attempt.
pub(crate) struct Given {
    pub step: Step,
    pub inputs: Vec<Output>,
}

pub(crate) const NONE: Budget = Budget {
    seconds: 0,
    tokens: 0,
    tool_calls: 0,
};

fn plus(a: Budget, b: Budget) -> Budget {
    Budget {
        seconds: a.seconds.saturating_add(b.seconds).min(MOST_OF_ANYTHING),
        tokens: a.tokens.saturating_add(b.tokens).min(MOST_OF_ANYTHING),
        tool_calls: a.tool_calls.saturating_add(b.tool_calls),
    }
}

fn minus(a: Budget, b: Budget) -> Budget {
    Budget {
        seconds: a.seconds.saturating_sub(b.seconds),
        tokens: a.tokens.saturating_sub(b.tokens),
        tool_calls: a.tool_calls.saturating_sub(b.tool_calls),
    }
}

fn least(a: Budget, b: Budget) -> Budget {
    Budget {
        seconds: a.seconds.min(b.seconds),
        tokens: a.tokens.min(b.tokens),
        tool_calls: a.tool_calls.min(b.tool_calls),
    }
}

/// One of `n` shares, rounded up.
pub(crate) fn share(b: Budget, n: u32) -> Budget {
    let n = n.max(1);
    Budget {
        seconds: b.seconds.div_ceil(n.into()),
        tokens: b.tokens.div_ceil(n.into()),
        tool_calls: b.tool_calls.div_ceil(n),
    }
}

/// Used and set aside, by a step and the steps inside it.
fn taken(steps: &[Step], id: &str) -> Budget {
    let inside = steps.iter().filter(|s| s.parent.as_deref() == Some(id));
    let own = steps.iter().find(|s| s.id == id);
    let own = own.map_or(NONE, |s| plus(s.used, s.given));
    inside.fold(own, |sum, s| plus(sum, taken(steps, &s.id)))
}

fn taken_by_run(run: &Run, steps: &[Step]) -> Budget {
    steps
        .iter()
        .fold(run.planning, |sum, s| plus(sum, plus(s.used, s.given)))
}

/// What a step can still use: no more than what is left of the run and of
/// every step it is inside of.
fn left(run: &Run, steps: &[Step], step: &Step) -> Budget {
    let mut left = minus(run.budget, taken_by_run(run, steps));
    let mut at = Some(step);
    while let Some(s) = at {
        left = least(left, minus(s.budget, taken(steps, &s.id)));
        at = parent(steps, s);
    }
    left
}

fn parent<'a>(steps: &'a [Step], step: &Step) -> Option<&'a Step> {
    let id = step.parent.as_ref()?;
    steps.iter().find(|s| s.id == *id)
}

/// Everything the step reads, and everything the steps around it read, is done.
fn is_ready(steps: &[Step], step: &Step) -> bool {
    let done = |id: &String| steps.iter().any(|s| s.id == *id && s.state == Completed);
    let inside = steps
        .iter()
        .filter(|s| s.parent.as_deref() == Some(&step.id));
    step.state == Queued
        && inside.into_iter().all(|s| s.state == Completed)
        && std::iter::successors(Some(step), |s| parent(steps, s)).all(|s| s.needs.iter().all(done))
}

/// Text that is safe to show and keep.
fn note(s: &str) -> String {
    cut(&remove_secrets(s).0, MOST_NOTE)
}

fn manifest(step: &str, text: &str) -> Manifest {
    let digest = Sha256::digest(text.as_bytes());
    Manifest {
        step: step.into(),
        bytes: text.len(),
        sha256: digest.iter().map(|b| format!("{b:02x}")).collect(),
    }
}

/// The exact thing the user is asked about. Any difference changes the code.
pub(crate) fn subject(run: &Run, step: &Step) -> Result<String> {
    let (action, target) = step.then.as_ref().context("this step has no action")?;
    Ok(serde_json::to_string_pretty(&json!({
        "run": run.id,
        "step": step.id,
        "for": run.actor,
        "workspace": run.workspace,
        "action": action,
        "target": target,
        "text": step.output,
        "expires": step.deadline,
    }))?)
}

fn to_text<T: Serialize>(v: &T) -> Result<String> {
    Ok(serde_json::to_string(v)?)
}

fn from_text<T: DeserializeOwned>(s: String) -> rusqlite::Result<T> {
    serde_json::from_str(&s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn actions(s: String) -> rusqlite::Result<Vec<Action>> {
    // A name this version does not know allows nothing.
    let names: Vec<String> = from_text(s)?;
    Ok(names.iter().filter_map(|n| plan::action(n)).collect())
}

const RUN: &str = "id, goal, actor, workspace, privacy, allowed, budget, deadline, at_once, state, \
     paused, created, plans, planning, version";

fn read_run(r: &Row) -> rusqlite::Result<Run> {
    Ok(Run {
        id: r.get(0)?,
        goal: r.get(1)?,
        actor: r.get(2)?,
        workspace: r.get(3)?,
        privacy: from_text(r.get(4)?)?,
        allowed: actions(r.get(5)?)?,
        budget: from_text(r.get(6)?)?,
        deadline: r.get(7)?,
        at_once: r.get(8)?,
        state: from_text(r.get(9)?)?,
        paused: r.get(10)?,
        created: r.get(11)?,
        plans: r.get(12)?,
        planning: from_text(r.get(13)?)?,
        version: r.get(14)?,
    })
}

const STEP: &str = "id, parent, role, worker, goal, needs, allowed, budget, deadline, \
     most_attempts, then_, may_split, state, attempt, complaint, output, manifest, approval, \
     used, given, version, owner, lease";

fn read_step(r: &Row) -> rusqlite::Result<Step> {
    let manifest: Option<String> = r.get(16)?;
    Ok(Step {
        id: r.get(0)?,
        parent: r.get(1)?,
        role: from_text(r.get(2)?)?,
        worker: r.get(3)?,
        goal: r.get(4)?,
        needs: from_text(r.get(5)?)?,
        allowed: actions(r.get(6)?)?,
        budget: from_text(r.get(7)?)?,
        deadline: r.get(8)?,
        most_attempts: r.get(9)?,
        then: from_text(r.get(10)?)?,
        may_split: r.get(11)?,
        state: from_text(r.get(12)?)?,
        attempt: r.get(13)?,
        complaint: r.get(14)?,
        output: r.get(15)?,
        manifest: manifest.map(from_text).transpose()?,
        approval: r.get(17)?,
        used: from_text(r.get(18)?)?,
        given: from_text(r.get(19)?)?,
        version: r.get(20)?,
        owner: r.get(21)?,
        lease: r.get(22)?,
    })
}

fn read_approval(r: &Row) -> rusqlite::Result<Approval> {
    Ok(Approval {
        id: r.get(0)?,
        run: r.get(1)?,
        step: r.get(2)?,
        action: r.get(3)?,
        subject: r.get(4)?,
        expires: r.get(5)?,
        state: r.get(6)?,
        code: r.get(7)?,
    })
}

const APPROVAL: &str = "id, run, step, action, subject, expires, state, code";

fn get_run(db: &Connection, id: &str) -> Result<Run> {
    db.query_row(
        &format!("SELECT {RUN} FROM runs WHERE id = ?1"),
        [id],
        read_run,
    )
    .optional()?
    .with_context(|| format!("there is no run {}", cut(id, 40)))
}

fn get_steps(db: &Connection, run: &str) -> Result<Vec<Step>> {
    let mut q = db.prepare_cached(&format!(
        "SELECT {STEP} FROM steps WHERE run = ?1 ORDER BY place"
    ))?;
    Ok(q.query_map([run], read_step)?.collect::<Result<_, _>>()?)
}

fn get_approval(db: &Connection, id: &str) -> Result<Approval> {
    db.query_row(
        &format!("SELECT {APPROVAL} FROM approvals WHERE id = ?1"),
        [id],
        read_approval,
    )
    .optional()?
    .with_context(|| format!("there is no question {}", cut(id, 40)))
}

fn random(db: &Connection) -> Result<String> {
    Ok(db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?)
}

fn event(
    tx: &Transaction,
    run: &Run,
    step: Option<&Step>,
    what: &str,
    now: i64,
    text: &str,
) -> Result<()> {
    let used = match step {
        Some(s) => s.used,
        None => {
            let steps = get_steps(tx, &run.id)?;
            steps.iter().fold(run.planning, |sum, s| plus(sum, s.used))
        }
    };
    tx.execute(
        "INSERT INTO events (run, time, step, what, attempt, used, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            run.id,
            now,
            step.map(|s| &s.id),
            what,
            step.map_or(0, |s| s.attempt),
            to_text(&used)?,
            note(text)
        ],
    )?;
    Ok(())
}

fn word(state: State) -> Result<String> {
    Ok(to_text(&state)?.trim_matches('"').into())
}

/// Save what changed about a run, if nobody else changed it since it was read.
fn save_run(tx: &Transaction, run: &mut Run) -> Result<()> {
    let n = tx.execute(
        "UPDATE runs SET state = ?3, paused = ?4, plans = ?5, planning = ?6, version = version + 1
         WHERE id = ?1 AND version = ?2",
        params![
            run.id,
            run.version,
            to_text(&run.state)?,
            run.paused,
            run.plans,
            to_text(&run.planning)?
        ],
    )?;
    ensure!(n == 1, "run {} was changed by something else", run.id);
    run.version += 1;
    Ok(())
}

fn move_run(tx: &Transaction, run: &mut Run, to: State, now: i64, text: &str) -> Result<()> {
    ensure!(
        run.state.run_may_become(to),
        "a run that is {:?} cannot become {to:?}",
        run.state
    );
    run.state = to;
    save_run(tx, run)?;
    event(tx, run, None, &word(to)?, now, text)
}

fn save_step(tx: &Transaction, run: &Run, s: &mut Step) -> Result<()> {
    let manifest = s.manifest.as_ref().map(to_text).transpose()?;
    let n = tx.execute(
        "UPDATE steps SET most_attempts = ?4, may_split = ?5, state = ?6, attempt = ?7,
             complaint = ?8, output = ?9, manifest = ?10, approval = ?11, used = ?12, given = ?13,
             owner = ?14, lease = ?15, version = version + 1
         WHERE run = ?1 AND id = ?2 AND version = ?3",
        params![
            run.id,
            s.id,
            s.version,
            s.most_attempts,
            s.may_split,
            to_text(&s.state)?,
            s.attempt,
            s.complaint,
            s.output,
            manifest,
            s.approval,
            to_text(&s.used)?,
            to_text(&s.given)?,
            s.owner,
            s.lease
        ],
    )?;
    ensure!(n == 1, "step {} was changed by something else", s.id);
    s.version += 1;
    Ok(())
}

fn move_step(
    tx: &Transaction,
    run: &Run,
    s: &mut Step,
    to: State,
    now: i64,
    text: &str,
) -> Result<()> {
    ensure!(
        s.state.step_may_become(to),
        "step {} is {:?} and cannot become {to:?}",
        s.id,
        s.state
    );
    let was_active = s.state.is_active();
    s.state = to;
    save_step(tx, run, s)?;
    if was_active && !to.is_active() {
        tx.execute(
            "UPDATE attempts SET ended = ?4, result = ?5
             WHERE run = ?1 AND step = ?2 AND attempt = ?3 AND ended IS NULL",
            params![
                run.id,
                s.id,
                s.attempt,
                now,
                note(if text.is_empty() { "done" } else { text })
            ],
        )?;
    }
    event(tx, run, Some(s), &word(to)?, now, text)
}

/// End a run. Completed steps stay as they are.
fn end(tx: &Transaction, run: &mut Run, to: State, now: i64, text: &str) -> Result<()> {
    let rest = if to == TimedOut { TimedOut } else { Cancelled };
    for mut s in get_steps(tx, &run.id)? {
        if !s.state.is_final() {
            move_step(tx, run, &mut s, rest, now, "the run ended")?;
        }
    }
    tx.execute(
        "UPDATE approvals SET state = 'expired', decided = ?2
         WHERE run = ?1 AND state IN ('waiting', 'given')",
        params![run.id, now],
    )?;
    move_run(tx, run, to, now, text)
}

fn insert(tx: &Transaction, run: &Run, planned: &[Planned]) -> Result<()> {
    let first: i64 = tx.query_row(
        "SELECT COUNT(*) FROM steps WHERE run = ?1",
        [&run.id],
        |r| r.get(0),
    )?;
    for (i, p) in planned.iter().enumerate() {
        let then = p.then.as_ref().map(|(a, t)| (a.name(), t));
        tx.execute(
            "INSERT INTO steps (run, place, id, parent, role, worker, goal, needs, allowed, budget,
                 deadline, most_attempts, then_, may_split, state, used, given)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16)",
            params![
                run.id,
                first + i as i64,
                p.id,
                p.parent,
                to_text(&p.role)?,
                p.worker,
                p.goal,
                to_text(&p.needs)?,
                to_text(&plan::names(&p.allowed))?,
                to_text(&p.budget)?,
                p.deadline,
                p.attempts,
                to_text(&then)?,
                p.may_split,
                to_text(&Queued)?,
                to_text(&NONE)?
            ],
        )?;
    }
    Ok(())
}

/// Nothing goes to another computer unless the user chose that.
fn stays_here(run: &Run, crew: &Crew, role: Role) -> Result<(), String> {
    let away = crew.member(role).is_some_and(|m| !m.here);
    match run.privacy {
        Privacy::Hybrid => Ok(()),
        _ if !away => Ok(()),
        Privacy::LocalOnly => {
            Err("its worker is on another computer, but this run is local".into())
        }
        Privacy::AskFirst => Err(
            "its worker is on another computer; asking before each use is not set up yet, so \
             choose a worker on this computer"
                .into(),
        ),
    }
}

fn propose(run: &Run, crew: &Crew, text: &str, room: Room) -> Result<Vec<Planned>, Refusal> {
    let planned = plan::check(&plan::read(text)?, room)?;
    for p in &planned {
        stays_here(run, crew, p.role).map_err(|why| Refusal {
            step: Some(p.id.clone()),
            action: None,
            why,
        })?;
    }
    Ok(planned)
}

pub struct Store(Connection);

impl Store {
    pub fn open(home: &Path) -> Result<Self> {
        let db = open_private(
            &home.join("teams.db"),
            &["CREATE TABLE runs (
                   id TEXT PRIMARY KEY,
                   goal TEXT NOT NULL, actor TEXT NOT NULL, workspace TEXT NOT NULL,
                   privacy TEXT NOT NULL, allowed TEXT NOT NULL, budget TEXT NOT NULL,
                   deadline INTEGER NOT NULL, at_once INTEGER NOT NULL,
                   state TEXT NOT NULL, paused INTEGER NOT NULL DEFAULT 0,
                   created INTEGER NOT NULL, plans INTEGER NOT NULL DEFAULT 0,
                   planning TEXT NOT NULL, version INTEGER NOT NULL DEFAULT 1
               );
               CREATE INDEX runs_by_state ON runs (state);
               CREATE TABLE steps (
                   run TEXT NOT NULL REFERENCES runs (id) ON DELETE CASCADE,
                   place INTEGER NOT NULL,
                   id TEXT NOT NULL, parent TEXT, role TEXT NOT NULL, worker TEXT NOT NULL,
                   goal TEXT NOT NULL, needs TEXT NOT NULL, allowed TEXT NOT NULL,
                   budget TEXT NOT NULL, deadline INTEGER NOT NULL,
                   most_attempts INTEGER NOT NULL, then_ TEXT NOT NULL,
                   may_split INTEGER NOT NULL, state TEXT NOT NULL,
                   attempt INTEGER NOT NULL DEFAULT 0 CHECK (attempt <= most_attempts),
                   complaint TEXT, output TEXT, manifest TEXT, approval TEXT,
                   used TEXT NOT NULL, given TEXT NOT NULL,
                   owner TEXT, lease INTEGER NOT NULL DEFAULT 0,
                   version INTEGER NOT NULL DEFAULT 1,
                   PRIMARY KEY (run, id)
               );
               CREATE TABLE attempts (
                   run TEXT NOT NULL, step TEXT NOT NULL, attempt INTEGER NOT NULL,
                   worker TEXT NOT NULL, inputs TEXT NOT NULL,
                   started INTEGER NOT NULL, ended INTEGER,
                   result TEXT NOT NULL DEFAULT '', used TEXT NOT NULL,
                   PRIMARY KEY (run, step, attempt),
                   FOREIGN KEY (run, step) REFERENCES steps (run, id) ON DELETE CASCADE
               );
               CREATE TABLE approvals (
                   id TEXT PRIMARY KEY,
                   run TEXT NOT NULL, step TEXT NOT NULL, action TEXT NOT NULL,
                   subject TEXT NOT NULL, expires INTEGER NOT NULL,
                   state TEXT NOT NULL DEFAULT 'waiting'
                       CHECK (state IN ('waiting', 'given', 'used', 'refused', 'expired')),
                   code TEXT NOT NULL DEFAULT '',
                   made INTEGER NOT NULL, decided INTEGER,
                   UNIQUE (run, step),
                   FOREIGN KEY (run, step) REFERENCES steps (run, id) ON DELETE CASCADE
               );
               CREATE TABLE events (
                   id INTEGER PRIMARY KEY AUTOINCREMENT,
                   run TEXT NOT NULL REFERENCES runs (id) ON DELETE CASCADE,
                   time INTEGER NOT NULL, step TEXT, what TEXT NOT NULL,
                   attempt INTEGER NOT NULL, used TEXT NOT NULL, note TEXT NOT NULL
               );
               CREATE INDEX events_by_run ON events (run, id);"],
        )?;
        Ok(Self(db))
    }

    fn begin(&self) -> Result<Transaction<'_>> {
        // Immediate: what is read here cannot change before it is written.
        Ok(Transaction::new_unchecked(
            &self.0,
            TransactionBehavior::Immediate,
        )?)
    }

    pub fn start(&self, new: &NewRun, now: i64) -> Result<Run> {
        ensure!(
            !new.goal.trim().is_empty() && new.goal.len() <= 2 * plan::MOST_GOAL_BYTES,
            "write a goal of at most {} bytes",
            2 * plan::MOST_GOAL_BYTES
        );
        for (name, s) in [("who it is for", &new.actor), ("workspace", &new.workspace)] {
            ensure!(
                !s.trim().is_empty() && s.len() <= 1000,
                "{name}: write 1 to 1000 bytes"
            );
        }
        let b = new.budget;
        ensure!(b.seconds > 0, "a run needs at least one second");
        ensure!(
            b.seconds.max(b.tokens) <= MOST_OF_ANYTHING,
            "the budget is too large"
        );
        ensure!(new.deadline > now, "the deadline is already over");
        ensure!(
            (1..=MOST_AT_ONCE).contains(&new.at_once),
            "a run may work on 1 to {MOST_AT_ONCE} steps at once"
        );
        let tx = self.begin()?;
        let id = random(&tx)?;
        tx.execute(
            "INSERT INTO runs (id, goal, actor, workspace, privacy, allowed, budget, deadline,
                 at_once, state, created, planning)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                id,
                new.goal,
                new.actor,
                new.workspace,
                to_text(&new.privacy)?,
                to_text(&plan::names(&new.allowed))?,
                to_text(&b)?,
                new.deadline,
                new.at_once,
                to_text(&Queued)?,
                now,
                to_text(&NONE)?
            ],
        )?;
        let run = get_run(&tx, &id)?;
        event(&tx, &run, None, "queued", now, "")?;
        tx.commit()?;
        Ok(run)
    }

    pub fn run(&self, id: &str) -> Result<Run> {
        get_run(&self.0, id)
    }

    /// The newest `most` runs, newest first.
    pub fn runs(&self, most: u32) -> Result<Vec<Run>> {
        let mut q = self.0.prepare(&format!(
            "SELECT {RUN} FROM runs ORDER BY created DESC, rowid DESC LIMIT ?1"
        ))?;
        Ok(q.query_map([most], read_run)?.collect::<Result<_, _>>()?)
    }

    pub fn steps(&self, run: &str) -> Result<Vec<Step>> {
        get_steps(&self.0, run)
    }

    /// What a run has used so far, planning included.
    pub fn used(&self, run: &str) -> Result<Budget> {
        let r = self.run(run)?;
        let steps = self.steps(run)?;
        Ok(steps.iter().fold(r.planning, |sum, s| plus(sum, s.used)))
    }

    pub fn attempts(&self, run: &str) -> Result<Vec<Attempt>> {
        let mut q = self.0.prepare(
            "SELECT step, attempt, worker, inputs, started, ended, result, used
             FROM attempts WHERE run = ?1 ORDER BY rowid",
        )?;
        let rows = q.query_map([run], |r| {
            Ok(Attempt {
                step: r.get(0)?,
                attempt: r.get(1)?,
                worker: r.get(2)?,
                inputs: from_text(r.get(3)?)?,
                started: r.get(4)?,
                ended: r.get(5)?,
                result: r.get(6)?,
                used: from_text(r.get(7)?)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// At most 500 events after the one with number `after`, oldest first.
    pub fn events(&self, run: &str, after: i64) -> Result<Vec<Event>> {
        let mut q = self.0.prepare(
            "SELECT id, time, step, what, attempt, used, note FROM events
             WHERE run = ?1 AND id > ?2 ORDER BY id LIMIT 500",
        )?;
        let rows = q.query_map(params![run, after], |r| {
            Ok(Event {
                id: r.get(0)?,
                time: r.get(1)?,
                step: r.get(2)?,
                what: r.get(3)?,
                attempt: r.get(4)?,
                used: from_text(r.get(5)?)?,
                note: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Questions of a run that wait for the user.
    pub fn approvals(&self, run: &str) -> Result<Vec<Approval>> {
        let mut q = self.0.prepare(&format!(
            "SELECT {APPROVAL} FROM approvals WHERE run = ?1 AND state = 'waiting' ORDER BY rowid"
        ))?;
        Ok(q.query_map([run], read_approval)?
            .collect::<Result<_, _>>()?)
    }

    /// The user's yes. `code` is `policy::approval` of the action and the
    /// subject that was shown. Only call this for something the user did.
    pub fn approve(&self, id: &str, code: &str, now: i64) -> Result<()> {
        let tx = self.begin()?;
        let a = get_approval(&tx, id)?;
        let action = plan::action(&a.action).context("this version does not know the action")?;
        ensure!(a.state == "waiting", "this question is already {}", a.state);
        ensure!(now < a.expires, "this question is too old; start a new run");
        ensure!(
            code == approval(action, &a.subject),
            "this yes is for something else; look at the question again"
        );
        tx.execute(
            "UPDATE approvals SET state = 'given', code = ?2, decided = ?3 WHERE id = ?1",
            params![id, code, now],
        )?;
        let run = get_run(&tx, &a.run)?;
        let steps = get_steps(&tx, &a.run)?;
        let step = steps.iter().find(|s| s.id == a.step);
        event(&tx, &run, step, "approved", now, "")?;
        tx.commit()?;
        Ok(())
    }

    /// The user's no. It ends the run; what was completed is kept.
    pub fn deny(&self, id: &str, now: i64) -> Result<()> {
        let tx = self.begin()?;
        let a = get_approval(&tx, id)?;
        ensure!(
            a.state == "waiting" || a.state == "given",
            "this question is already {}",
            a.state
        );
        tx.execute(
            "UPDATE approvals SET state = 'refused', decided = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        let mut run = get_run(&tx, &a.run)?;
        let text = format!("you said no to: {}", a.action);
        end(&tx, &mut run, Cancelled, now, &text)?;
        tx.commit()?;
        Ok(())
    }

    /// Begin no new steps. What is being worked on is finished first.
    pub fn pause(&self, run: &str, now: i64) -> Result<()> {
        self.set_paused(run, true, now)
    }

    /// Allow new steps again. `Engine::run` continues the run.
    pub fn resume(&self, run: &str, now: i64) -> Result<()> {
        self.set_paused(run, false, now)
    }

    fn set_paused(&self, id: &str, paused: bool, now: i64) -> Result<()> {
        let tx = self.begin()?;
        let mut run = get_run(&tx, id)?;
        ensure!(!run.state.is_final(), "this run is already over");
        if run.paused != paused {
            run.paused = paused;
            save_run(&tx, &mut run)?;
            let what = if paused { "paused" } else { "resumed" };
            event(&tx, &run, None, what, now, "")?;
        }
        tx.commit()?;
        Ok(())
    }

    /// End the run now. Workers are told to stop. Safe to repeat.
    pub fn stop(&self, id: &str, now: i64) -> Result<()> {
        self.close(id, Cancelled, now, "you stopped it")
    }

    pub(crate) fn close(&self, id: &str, to: State, now: i64, text: &str) -> Result<()> {
        let tx = self.begin()?;
        let mut run = get_run(&tx, id)?;
        if !run.state.is_final() {
            end(&tx, &mut run, to, now, text)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Stop every run that is not over. Returns how many there were.
    pub fn stop_all(&self, now: i64) -> Result<usize> {
        let tx = self.begin()?;
        let mut n = 0;
        let all: Vec<Run> = tx
            .prepare(&format!("SELECT {RUN} FROM runs"))?
            .query_map([], read_run)?
            .collect::<Result<_, _>>()?;
        for mut run in all.into_iter().filter(|r| !r.state.is_final()) {
            end(&tx, &mut run, Cancelled, now, "you stopped everything")?;
            n += 1;
        }
        tx.commit()?;
        Ok(n)
    }

    /// Erase a run that is over, with all its texts.
    pub fn forget(&self, id: &str) -> Result<()> {
        let tx = self.begin()?;
        ensure!(
            get_run(&tx, id)?.state.is_final(),
            "stop the run before erasing it"
        );
        tx.execute("DELETE FROM runs WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// Take a plan. A refused one changes nothing except the record.
    pub(crate) fn accept(
        &self,
        id: &str,
        text: &str,
        crew: &Crew,
        now: i64,
    ) -> Result<Result<(), Refusal>> {
        let tx = self.begin()?;
        let run = get_run(&tx, id)?;
        ensure!(run.state == Queued, "this run is already {:?}", run.state);
        ensure!(
            get_steps(&tx, id)?.is_empty(),
            "this run already has a plan"
        );
        let planned = propose(
            &run,
            crew,
            text,
            Room {
                crew,
                parent: None,
                allowed: &run.allowed,
                budget: minus(run.budget, run.planning),
                deadline: run.deadline,
                now,
                depth: 1,
                taken: BTreeSet::new(),
                readable: vec![],
            },
        );
        let result = match planned {
            Ok(planned) => {
                insert(&tx, &run, &planned)?;
                let text = format!("{} steps", planned.len());
                event(&tx, &run, None, "planned", now, &text)?;
                Ok(())
            }
            Err(refusal) => {
                event(&tx, &run, None, "refused", now, &refusal.to_string())?;
                Err(refusal)
            }
        };
        tx.commit()?;
        Ok(result)
    }

    /// Set a share of the budget aside before a manager is asked, so that it
    /// counts even if the program is stopped meanwhile. None: no tries left.
    pub(crate) fn before_planning(&self, id: &str, now: i64) -> Result<Option<Budget>> {
        let tx = self.begin()?;
        let mut run = get_run(&tx, id)?;
        ensure!(run.state == Queued, "this run is already {:?}", run.state);
        ensure!(
            get_steps(&tx, id)?.is_empty(),
            "this run already has a plan"
        );
        ensure!(!run.paused, "this run is paused");
        if run.plans >= MOST_PLANS {
            return Ok(None);
        }
        // At most a quarter each time: the steps need the rest.
        let mut given = share(minus(run.budget, run.planning), 4);
        given.seconds = given
            .seconds
            .min(u64::try_from(run.deadline.saturating_sub(now)).unwrap_or(0));
        if given.seconds == 0 || given.tokens == 0 {
            return Ok(None);
        }
        run.plans += 1;
        run.planning = plus(run.planning, given);
        save_run(&tx, &mut run)?;
        tx.commit()?;
        Ok(Some(given))
    }

    /// Replace what was set aside by what was used.
    pub(crate) fn after_planning(&self, id: &str, given: Budget, used: Budget) -> Result<()> {
        let tx = self.begin()?;
        let mut run = get_run(&tx, id)?;
        run.planning = plus(minus(run.planning, given), used);
        save_run(&tx, &mut run)?;
        tx.commit()?;
        Ok(())
    }

    /// Whether this crew can go on with the steps that are left.
    pub(crate) fn check_crew(&self, id: &str, crew: &Crew) -> Result<()> {
        let run = self.run(id)?;
        let steps = self.steps(id)?;
        for s in steps.iter().filter(|s| !s.state.is_final()) {
            if crew.member(s.role).is_none_or(|m| m.version != s.worker) {
                bail!(
                    "step {} was planned for the {:?} worker {}, which is not set up now; put it \
                     back or stop this run",
                    s.id,
                    s.role,
                    s.worker
                );
            }
            if let Err(why) = stays_here(&run, crew, s.role) {
                bail!("step {}: {why}", s.id);
            }
            ensure!(
                s.then.is_none() || crew.acts,
                "step {}: nothing is set up to carry out its action",
                s.id
            );
        }
        Ok(())
    }

    /// End what is too late, and take back steps from engines that are gone.
    pub(crate) fn tidy(&self, id: &str, now: i64) -> Result<()> {
        let tx = self.begin()?;
        let mut run = get_run(&tx, id)?;
        if run.state.is_final() {
            return Ok(());
        }
        if run.deadline <= now {
            end(
                &tx,
                &mut run,
                TimedOut,
                now,
                "the deadline of the run is over",
            )?;
            tx.commit()?;
            return Ok(());
        }
        for mut s in get_steps(&tx, id)? {
            if s.state.is_final() || (s.state.is_active() && s.lease > now) {
                continue;
            }
            if s.state.is_active() {
                // Nobody knows what it used, so all it was given counts.
                let given = std::mem::replace(&mut s.given, NONE);
                settle(&tx, &run, &mut s, given)?;
                if s.approval.is_some() {
                    let text = "the program was stopped during an approved action, which may or \
                                may not have happened; look before you start a new run";
                    move_step(&tx, &run, &mut s, Failed, now, text)?;
                    end(
                        &tx,
                        &mut run,
                        Failed,
                        now,
                        &format!("step {}: {text}", s.id),
                    )?;
                    break;
                }
                if s.deadline > now {
                    if again(&tx, &mut run, &mut s, now, "the program was stopped")? {
                        continue;
                    }
                    break;
                }
            }
            if s.deadline <= now {
                move_step(&tx, &run, &mut s, TimedOut, now, "its deadline is over")?;
                let text = format!("the deadline of step {} is over", s.id);
                end(&tx, &mut run, TimedOut, now, &text)?;
                break;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Give the next step that is ready to `owner`, for one attempt.
    pub(crate) fn lease(&self, id: &str, owner: &str, now: i64) -> Result<Option<Given>> {
        let tx = self.begin()?;
        let mut run = get_run(&tx, id)?;
        let steps = get_steps(&tx, id)?;
        let active = steps.iter().filter(|s| s.state.is_active()).count();
        if run.state.is_final() || run.paused || active >= run.at_once as usize {
            return Ok(None);
        }
        let Some(mut s) = steps.iter().find(|s| is_ready(&steps, s)).cloned() else {
            return Ok(None);
        };
        let rest = left(&run, &steps, &s);
        let empty = rest.seconds == 0
            || (s.budget.tokens > 0 && rest.tokens == 0)
            || (s.budget.tool_calls > 0 && rest.tool_calls == 0);
        if empty {
            move_step(&tx, &run, &mut s, Failed, now, "its budget is used up")?;
            let text = format!("the budget of step {} is used up", s.id);
            end(&tx, &mut run, Failed, now, &text)?;
            tx.commit()?;
            return Ok(None);
        }
        // One share for each attempt that is left, so that a bad first
        // attempt cannot use up the budget of the second.
        s.given = share(rest, s.most_attempts - s.attempt);
        s.given.seconds = s
            .given
            .seconds
            .min(u64::try_from(s.deadline.saturating_sub(now)).unwrap_or(0));
        if s.given.seconds == 0 {
            return Ok(None);
        }
        s.attempt += 1;
        s.owner = Some(owner.into());
        s.lease = now.saturating_add(LEASE);

        let read = |o: &&Step| s.needs.contains(&o.id) || o.parent.as_ref() == Some(&s.id);
        let inputs: Vec<Output> = steps
            .iter()
            .filter(read)
            .map(|o| Output {
                step: o.id.clone(),
                text: o.output.clone().unwrap_or_default(),
                used: o.used,
            })
            .collect();
        let manifests: Vec<_> = inputs.iter().map(|o| manifest(&o.step, &o.text)).collect();
        if run.state != Executing {
            move_run(&tx, &mut run, Executing, now, "")?;
        }
        move_step(&tx, &run, &mut s, Leased, now, "")?;
        tx.execute(
            "INSERT INTO attempts (run, step, attempt, worker, inputs, started, used)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                run.id,
                s.id,
                s.attempt,
                s.worker,
                to_text(&manifests)?,
                now,
                to_text(&NONE)?
            ],
        )?;
        tx.commit()?;
        Ok(Some(Given { step: s, inputs }))
    }

    /// Move a step that belongs to this engine one state on. False if it was
    /// taken away or stopped.
    pub(crate) fn advance(&self, id: &str, step: &mut Step, to: State, now: i64) -> Result<bool> {
        let tx = self.begin()?;
        let run = get_run(&tx, id)?;
        let steps = get_steps(&tx, id)?;
        if !steps
            .iter()
            .any(|s| s.id == step.id && s.version == step.version)
        {
            return Ok(false);
        }
        step.lease = now.saturating_add(LEASE);
        move_step(&tx, &run, step, to, now, "")?;
        tx.commit()?;
        Ok(true)
    }

    /// Say that this engine is still alive.
    pub(crate) fn renew(&self, id: &str, owner: &str, now: i64) -> Result<()> {
        self.0.execute(
            "UPDATE steps SET lease = ?3 WHERE run = ?1 AND owner = ?2
             AND state IN ('\"leased\"', '\"executing\"', '\"verifying\"')",
            params![id, owner, now.saturating_add(LEASE)],
        )?;
        Ok(())
    }

    /// Record how an attempt ended. A refusal is returned for the gate.
    pub(crate) fn finish(
        &self,
        id: &str,
        leased: &Step,
        how: End,
        used: Budget,
        crew: &Crew,
        now: i64,
    ) -> Result<Option<Refusal>> {
        let tx = self.begin()?;
        let mut run = get_run(&tx, id)?;
        let steps = get_steps(&tx, id)?;
        let found = steps.into_iter().find(|s| s.id == leased.id);
        let mut s = found.context("the step is gone")?;
        // Another engine took the step over and has already counted this attempt.
        if s.owner != leased.owner || s.attempt != leased.attempt {
            return Ok(None);
        }
        if s.state.is_final() || s.version != leased.version {
            // Stopped meanwhile: the result does not count, what it used does.
            if matches!(how, End::Acted) {
                let text = "the approved action was already carried out";
                event(&tx, &run, Some(&s), "acted", now, text)?;
                tx.commit()?;
            } else if s.given != NONE {
                s.given = NONE;
                settle(&tx, &run, &mut s, used)?;
                save_step(&tx, &run, &mut s)?;
                event(
                    &tx,
                    &run,
                    Some(&s),
                    &word(s.state)?,
                    now,
                    "the worker has stopped",
                )?;
                tx.commit()?;
            }
            return Ok(None);
        }
        s.given = NONE;
        settle(&tx, &run, &mut s, used)?;
        let mut refused = None;
        match how {
            End::Passed(text) => {
                s.manifest = Some(manifest(&s.id, &text));
                s.output = Some(text);
                s.complaint = None;
                let action = s.then.as_ref().map(|(a, _)| {
                    plan::action(a).context("this version does not know the action of the step")
                });
                let action = action.transpose()?;
                match action.filter(|a| a.needs_approval()) {
                    None => move_step(&tx, &run, &mut s, Completed, now, "")?,
                    Some(action) => {
                        let question = random(&tx)?;
                        s.approval = Some(question.clone());
                        let text = format!("needs your yes to {}", action.name());
                        let subject = subject(&run, &s)?;
                        move_step(&tx, &run, &mut s, WaitingForApproval, now, &text)?;
                        tx.execute(
                            "INSERT INTO approvals (id, run, step, action, subject, expires, made)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                            params![
                                question,
                                run.id,
                                s.id,
                                action.name(),
                                subject,
                                s.deadline,
                                now
                            ],
                        )?;
                    }
                }
            }
            End::Acted => move_step(&tx, &run, &mut s, Completed, now, "")?,
            End::NotActed(why) => {
                // Never tried again by itself: it may have happened in part.
                move_step(&tx, &run, &mut s, Failed, now, &why)?;
                end(&tx, &mut run, Failed, now, &format!("step {} failed", s.id))?;
            }
            End::Failed(why) => {
                again(&tx, &mut run, &mut s, now, &why)?;
            }
            End::Split(text) => {
                // As the file has it now, with what this attempt used.
                save_step(&tx, &run, &mut s)?;
                let steps = get_steps(&tx, id)?;
                let depth = std::iter::successors(Some(&s), |s| parent(&steps, s)).count();
                let planned = propose(
                    &run,
                    crew,
                    &text,
                    Room {
                        crew,
                        parent: Some(&s.id),
                        allowed: &s.allowed,
                        budget: left(&run, &steps, &s),
                        deadline: s.deadline,
                        now,
                        depth: depth + 1,
                        taken: steps.iter().map(|s| s.id.clone()).collect(),
                        readable: s.needs.clone(),
                    },
                );
                match planned {
                    Ok(planned) => {
                        insert(&tx, &run, &planned)?;
                        s.may_split = false;
                        // It still has to do its own work with their outputs.
                        s.most_attempts += 1;
                        s.complaint = None;
                        let text = format!("split into {} smaller steps", planned.len());
                        move_step(&tx, &run, &mut s, Queued, now, &text)?;
                    }
                    Err(r) => {
                        event(&tx, &run, Some(&s), "refused", now, &r.to_string())?;
                        again(&tx, &mut run, &mut s, now, &r.to_string())?;
                        refused = Some(r);
                    }
                }
            }
        }
        if !run.state.is_final() {
            rest(&tx, &mut run, now)?;
        }
        tx.commit()?;
        Ok(refused)
    }

    /// Use up a given approval and take its step. After this the action is
    /// never tried again, whatever happens.
    pub(crate) fn take_approved(
        &self,
        id: &str,
        owner: &str,
        now: i64,
    ) -> Result<Option<(Step, Approval)>> {
        let tx = self.begin()?;
        let mut run = get_run(&tx, id)?;
        if run.state.is_final() || run.paused {
            return Ok(None);
        }
        let given = tx
            .query_row(
                &format!(
                    "SELECT {APPROVAL} FROM approvals
                     WHERE run = ?1 AND state = 'given' AND expires > ?2 ORDER BY rowid LIMIT 1"
                ),
                params![id, now],
                read_approval,
            )
            .optional()?;
        let Some(a) = given else { return Ok(None) };
        let steps = get_steps(&tx, id)?;
        let mut s = steps
            .into_iter()
            .find(|s| s.id == a.step && s.approval.as_ref() == Some(&a.id))
            .context("the step of this question is gone")?;
        tx.execute("UPDATE approvals SET state = 'used' WHERE id = ?1", [&a.id])?;
        s.owner = Some(owner.into());
        s.lease = now.saturating_add(LEASE);
        if run.state != Executing {
            move_run(&tx, &mut run, Executing, now, "")?;
        }
        move_step(&tx, &run, &mut s, Executing, now, "you said yes")?;
        tx.commit()?;
        Ok(Some((s, a)))
    }

    pub(crate) fn new_owner(&self) -> Result<String> {
        random(&self.0)
    }
}

/// Count what an attempt used.
fn settle(tx: &Transaction, run: &Run, s: &mut Step, used: Budget) -> Result<()> {
    s.used = plus(s.used, used);
    let old: Option<String> = tx
        .query_row(
            "SELECT used FROM attempts WHERE run = ?1 AND step = ?2 AND attempt = ?3",
            params![run.id, s.id, s.attempt],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(old) = old {
        tx.execute(
            "UPDATE attempts SET used = ?4 WHERE run = ?1 AND step = ?2 AND attempt = ?3",
            params![
                run.id,
                s.id,
                s.attempt,
                to_text(&plus(from_text(old)?, used))?
            ],
        )?;
    }
    Ok(())
}

/// Queue another attempt, or fail the step and its run. True if queued.
fn again(tx: &Transaction, run: &mut Run, s: &mut Step, now: i64, why: &str) -> Result<bool> {
    let why = note(why);
    s.complaint = Some(why.clone());
    if s.deadline <= now {
        move_step(tx, run, s, TimedOut, now, &why)?;
        let text = format!("the deadline of step {} is over", s.id);
        end(tx, run, TimedOut, now, &text)?;
        return Ok(false);
    }
    if s.attempt >= s.most_attempts {
        move_step(tx, run, s, Failed, now, &why)?;
        let text = format!("step {} failed after {} attempts", s.id, s.attempt);
        end(tx, run, Failed, now, &text)?;
        return Ok(false);
    }
    move_step(tx, run, s, Queued, now, &why)?;
    Ok(true)
}

/// Complete the run, or let it wait, if there is nothing else to do.
fn rest(tx: &Transaction, run: &mut Run, now: i64) -> Result<()> {
    let steps = get_steps(tx, &run.id)?;
    if steps.iter().all(|s| s.state == Completed) {
        move_run(tx, run, Completed, now, "")
    } else if steps
        .iter()
        .all(|s| !s.state.is_active() && !is_ready(&steps, s))
    {
        move_run(tx, run, WaitingForApproval, now, "")
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Member;

    #[test]
    fn only_the_first_of_two_changes_to_one_version_is_saved() {
        let home = std::env::temp_dir().join(format!("langrad-teams-cas-{}", std::process::id()));
        let store = Store::open(&home).unwrap();
        let budget = Budget {
            seconds: 10,
            tokens: 10,
            tool_calls: 1,
        };
        let new = NewRun {
            goal: "test goal".into(),
            actor: "test user".into(),
            workspace: "test workspace".into(),
            privacy: Privacy::LocalOnly,
            allowed: vec![],
            budget,
            deadline: 100,
            at_once: 1,
        };
        let mut run = store.start(&new, 1).unwrap();
        let crew = Crew {
            members: vec![Member {
                role: Role::Developer,
                version: "v1".into(),
                tools: vec![],
                here: true,
            }],
            acts: false,
        };
        let step = json!({"id": "a", "role": "developer", "goal": "test", "budget": budget});
        let plan = json!({ "steps": [step] }).to_string();
        store.accept(&run.id, &plan, &crew, 1).unwrap().unwrap();

        let mut step = store.steps(&run.id).unwrap().remove(0);
        let (mut same_step, mut same_run) = (step.clone(), run.clone());
        let tx = store.begin().unwrap();
        save_step(&tx, &run, &mut step).unwrap();
        assert!(save_step(&tx, &run, &mut same_step).is_err());
        // Whoever has the new version can go on
        save_step(&tx, &run, &mut step).unwrap();
        save_run(&tx, &mut run).unwrap();
        assert!(save_run(&tx, &mut same_run).is_err());
        tx.commit().unwrap();
        // Windows erases no file that is still open.
        drop(store);
        std::fs::remove_dir_all(&home).unwrap();
    }
}

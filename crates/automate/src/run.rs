//! Running what was noted, one action after another.

use crate::{
    Action, Automations, Condition, NotSetUp, Outgoing, Workflow, find, log, proposal::propose,
    workflow::BIGGEST_TEXT,
};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
};

/// How long after its time limit a run counts as abandoned
const SPARE: i64 = 60;

/// Asks a worker on this computer. It gets no way to reach the automations.
pub trait Ask {
    /// It must give up after `seconds`; a later answer is not used.
    fn ask(
        &self,
        worker: &str,
        version: Option<i64>,
        question: &str,
        seconds: i64,
    ) -> Result<String>;
}

impl Ask for NotSetUp {
    fn ask(&self, _: &str, _: Option<i64>, _: &str, _: i64) -> Result<String> {
        bail!("asking a worker is not set up in this program")
    }
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Run {
    pub id: i64,
    pub workflow: i64,
    pub revision: i64,
    /// What started it, such as `2026-10-25T07:30[Europe/Berlin]`
    pub occurrence: String,
    pub created: i64,
    /// waiting, running, done, not met, failed or cancelled
    pub state: String,
    pub attempt: i64,
    /// How many actions are finished
    pub steps: usize,
    pub finished: Option<i64>,
    pub problem: String,
}

/// What one action would do.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Planned {
    pub action: Action,
    pub needs_approval: bool,
    /// Why it could not be done now
    pub problem: Option<String>,
}

/// A run that this program has taken
struct Taken {
    id: i64,
    claim: i64,
    workflow: i64,
    spec: Workflow,
    input: Value,
    attempt: i64,
    steps: usize,
    answer: Option<String>,
}

enum End {
    Done,
    NotMet(String),
    Paused,
    /// Cancelled, or taken over by another program
    Lost,
    Failed {
        why: String,
        /// Whether trying again could help
        again: bool,
    },
}

fn failed<T>(r: Result<T>, again: bool) -> Result<T, End> {
    r.map_err(|e| End::Failed {
        why: format!("{e:#}"),
        again,
    })
}

const RUN: &str = "SELECT id, workflow, revision, occurrence, created, state, attempt, steps, finished, problem FROM runs";

fn read(r: &Row) -> rusqlite::Result<Run> {
    Ok(Run {
        id: r.get(0)?,
        workflow: r.get(1)?,
        revision: r.get(2)?,
        occurrence: r.get(3)?,
        created: r.get(4)?,
        state: r.get(5)?,
        attempt: r.get(6)?,
        steps: r.get(7)?,
        finished: r.get(8)?,
        problem: r.get(9)?,
    })
}

/// Wait for another attempt, or give up.
fn fail(
    db: &Connection,
    (id, claim, workflow, attempt): (i64, i64, i64, i64),
    wait: Option<i64>,
    why: &str,
    now: i64,
) -> Result<()> {
    let state = if wait.is_some() { "waiting" } else { "failed" };
    let finished = wait.is_none().then_some(now);
    let n = db.execute(
        "UPDATE runs SET state = ?3, at = ?4, problem = ?5, finished = ?6, claim = claim + 1
         WHERE id = ?1 AND claim = ?2 AND state = 'running'",
        params![id, claim, state, now + wait.unwrap_or(0), why, finished],
    )?;
    if n == 1 {
        let next = wait.map_or("gave up".into(), |w| format!("next attempt in {w} s"));
        let text = format!("attempt {attempt} failed: {why}; {next}");
        log(db, workflow, Some(id), now, &text)?;
    }
    Ok(())
}

impl Automations {
    pub fn run(&self, id: i64) -> Result<Run> {
        self.db
            .query_row(&format!("{RUN} WHERE id = ?1"), [id], read)
            .optional()?
            .with_context(|| format!("there is no run {id}"))
    }

    /// The runs of a workflow, newest first.
    pub fn runs(&self, workflow: i64, most: u32) -> Result<Vec<Run>> {
        find(&self.db, workflow)?;
        let mut q = self.db.prepare(&format!(
            "{RUN} WHERE workflow = ?1 ORDER BY id DESC LIMIT ?2"
        ))?;
        let all = q.query_map(params![workflow, most], read)?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    /// Stop a run and withdraw what it proposed. Files it wrote stay.
    pub fn cancel(&mut self, id: i64, now: i64) -> Result<()> {
        let run = self.run(id)?;
        let tx = self.tx()?;
        let n = tx.execute(
            "UPDATE runs SET state = 'cancelled', finished = ?2, claim = claim + 1
             WHERE id = ?1 AND state IN ('waiting', 'running')",
            [id, now],
        )?;
        if n == 0 {
            ensure!(
                run.state == "cancelled",
                "this run is over; reject its proposals instead"
            );
            return Ok(());
        }
        tx.execute(
            "UPDATE proposals SET state = 'withdrawn', result = 'the run was cancelled'
             WHERE run = ?1 AND state IN ('waiting', 'approved')",
            [id],
        )?;
        log(&tx, run.workflow, Some(id), now, "cancelled")?;
        tx.commit()?;
        Ok(())
    }

    /// Runs whose program was stopped are tried again or given up.
    pub(crate) fn recover_runs(&mut self, now: i64) -> Result<()> {
        let tx = self.tx()?;
        let mut q = tx.prepare(
            "SELECT id, claim, workflow, attempt, spec FROM runs
             WHERE state = 'running' AND at < ?1",
        )?;
        let all: Vec<((i64, i64, i64, i64), String)> = q
            .query_map([now], |r| {
                Ok(((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?), r.get(4)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(q);
        for (run, spec) in all {
            let spec: Workflow = serde_json::from_str(&spec)?;
            let why = "the program was stopped while it ran";
            fail(&tx, run, spec.retry.wait(run.3), why, now)?;
        }
        tx.commit()?;
        Ok(())
    }

    fn take(&mut self, now: i64) -> Result<Option<Taken>> {
        let tx = self.tx()?;
        let row = tx
            .query_row(
                "SELECT runs.id, claim, workflow, runs.spec, input, attempt, steps, answer
                 FROM runs JOIN workflows ON workflows.id = workflow
                 WHERE state = 'waiting' AND at <= ?1 AND NOT paused
                 ORDER BY at, runs.id LIMIT 1",
                [now],
                |r| {
                    let texts: (String, String) = (r.get(3)?, r.get(4)?);
                    Ok((
                        (r.get(0)?, r.get(1)?, r.get(2)?),
                        texts,
                        (r.get(5)?, r.get(6)?, r.get(7)?),
                    ))
                },
            )
            .optional()?;
        let Some(((id, claim, workflow), (spec, input), (attempt, steps, answer))) = row else {
            return Ok(None);
        };
        let (claim, attempt): (i64, i64) = (claim, attempt);
        let taken = Taken {
            id,
            claim: claim + 1,
            workflow,
            spec: serde_json::from_str(&spec)?,
            input: serde_json::from_str(&input)?,
            attempt: attempt + 1,
            steps,
            answer,
        };
        tx.execute(
            "UPDATE runs SET state = 'running', claim = ?2, attempt = ?3, at = ?4 WHERE id = ?1",
            params![
                id,
                taken.claim,
                taken.attempt,
                now + taken.spec.most_seconds + SPARE
            ],
        )?;
        tx.commit()?;
        Ok(Some(taken))
    }

    /// Run the next one that is due, if there is one. `clock` gives seconds
    /// since 1970 and is asked again and again, for the time limit.
    pub fn run_next(&mut self, clock: &dyn Fn() -> i64, ask: &dyn Ask) -> Result<Option<Run>> {
        let start = clock();
        let Some(mut run) = self.take(start)? else {
            return Ok(None);
        };
        let end = match self.work(&mut run, start, clock, ask) {
            Ok(()) => End::Done,
            Err(end) => end,
        };
        let now = clock();
        let tx = self.tx()?;
        let finish = |state: &str, problem: &str, text: &str| -> Result<()> {
            let n = tx.execute(
                "UPDATE runs SET state = ?3, finished = ?4, problem = ?5
                 WHERE id = ?1 AND claim = ?2 AND state = 'running'",
                params![run.id, run.claim, state, now, problem],
            )?;
            if n == 1 {
                log(&tx, run.workflow, Some(run.id), now, text)?;
            }
            Ok(())
        };
        match end {
            End::Done => finish("done", "", "done")?,
            End::NotMet(why) => finish("not met", &why, &why)?,
            End::Paused => {
                tx.execute(
                    "UPDATE runs SET state = 'waiting', at = ?3, attempt = attempt - 1
                     WHERE id = ?1 AND claim = ?2 AND state = 'running'",
                    params![run.id, run.claim, now],
                )?;
            }
            End::Lost => {}
            End::Failed { why, again } => {
                let wait = again.then(|| run.spec.retry.wait(run.attempt)).flatten();
                let run = (run.id, run.claim, run.workflow, run.attempt);
                fail(&tx, run, wait, &why, now)?;
            }
        }
        tx.commit()?;
        Ok(Some(self.run(run.id)?))
    }

    fn work(
        &mut self,
        run: &mut Taken,
        start: i64,
        clock: &dyn Fn() -> i64,
        ask: &dyn Ask,
    ) -> Result<(), End> {
        if run.steps == 0
            && let Some(c) = run.spec.conditions.iter().find(|c| !c.is_met(&run.input))
        {
            return Err(End::NotMet(format!(
                "the condition on {} is not met",
                c.field
            )));
        }
        while run.steps < run.spec.actions.len() {
            let left = run.spec.most_seconds - (clock() - start);
            let limit = |left: i64| {
                let why = format!("it took longer than {} seconds", run.spec.most_seconds);
                if left > 0 {
                    Ok(())
                } else {
                    Err(End::Failed { why, again: false })
                }
            };
            limit(left)?;
            self.still(run)?;
            let action = failed(
                run.spec.actions[run.steps].filled(&run.input, run.answer.as_deref()),
                false,
            )?;
            let mut answer = None;
            match &action {
                Action::AskWorker {
                    worker,
                    version,
                    question,
                } => {
                    let text = failed(ask.ask(worker, *version, question, left), true)?;
                    limit(run.spec.most_seconds - (clock() - start))?;
                    if text.len() > BIGGEST_TEXT {
                        return Err(End::Failed {
                            why: "the answer of the worker is too long".into(),
                            again: false,
                        });
                    }
                    answer = Some(text);
                }
                Action::WriteFile { path, text } => {
                    failed(write(&self.home, run.workflow, path, text), true)?;
                }
                _ => {}
            }
            self.finish_step(run, &action, answer, clock())?;
        }
        Ok(())
    }

    /// Whether this program still has the run and may go on.
    fn still(&self, run: &Taken) -> Result<(), End> {
        let paused = self
            .db
            .query_row(
                "SELECT paused FROM runs JOIN workflows ON workflows.id = workflow
                 WHERE runs.id = ?1 AND claim = ?2 AND state = 'running'",
                [run.id, run.claim],
                |r| r.get(0),
            )
            .optional();
        match failed(paused.map_err(Into::into), true)? {
            None => Err(End::Lost),
            Some(true) => Err(End::Paused),
            Some(false) => Ok(()),
        }
    }

    /// Note that an action is finished, together with what it leaves here.
    fn finish_step(
        &mut self,
        run: &mut Taken,
        action: &Action,
        answer: Option<String>,
        now: i64,
    ) -> Result<(), End> {
        if answer.is_some() {
            run.answer = answer;
        }
        let tx = failed(self.tx(), true)?;
        let n = tx.execute(
            "UPDATE runs SET steps = ?3, answer = ?4
             WHERE id = ?1 AND claim = ?2 AND state = 'running'",
            params![run.id, run.claim, run.steps + 1, run.answer],
        );
        if failed(n.map_err(Into::into), true)? == 0 {
            return Err(End::Lost);
        }
        let note = |text: &str| log(&tx, run.workflow, Some(run.id), now, text);
        let outgoing = match action {
            Action::Note { text } => {
                failed(note(text), true)?;
                None
            }
            Action::AskWorker { worker, .. } => {
                failed(note(&format!("{worker} answered")), true)?;
                None
            }
            Action::WriteFile { path, .. } => {
                failed(note(&format!("wrote {path}")), true)?;
                None
            }
            Action::Send {
                connector,
                to,
                text,
            } => {
                let (_, kind) = failed(connector_of(&tx, connector), false)?;
                Some(Outgoing::Message {
                    connector: connector.clone(),
                    kind,
                    to: to.clone(),
                    text: text.clone(),
                })
            }
            Action::WriteOutside { path, text } => Some(Outgoing::File {
                path: path.clone(),
                text: text.clone(),
            }),
        };
        if let Some(outgoing) = outgoing {
            let expires = now + run.spec.approval_seconds;
            failed(
                propose(&tx, (run.id, run.steps, 0), &outgoing, now, expires),
                false,
            )?;
            failed(note("made a proposal that waits for approval"), true)?;
        }
        failed(tx.commit().map_err(Into::into), true)?;
        run.steps += 1;
        Ok(())
    }

    /// What a workflow would do with `input`. Nothing is asked, written, noted
    /// or proposed. Nothing is returned if a condition is not met.
    pub fn dry_run(&self, workflow: &Workflow, input: &Value) -> Result<Option<Vec<Planned>>> {
        workflow.check()?;
        ensure!(input.is_object(), "give the fields as a JSON object");
        let met = |c: &Condition| c.is_met(input);
        if !workflow.conditions.iter().all(met) {
            return Ok(None);
        }
        let mut answer = None;
        let mut all = Vec::new();
        for action in &workflow.actions {
            let (action, mut problem) = match action.filled(input, answer.as_deref()) {
                Ok(filled) => (filled, None),
                Err(e) => (action.clone(), Some(format!("{e:#}"))),
            };
            if let Action::AskWorker { worker, .. } = &action {
                answer = Some(format!("[answer of {worker}]"));
            }
            if let Action::Send { connector, .. } = &action
                && let Err(e) = connector_of(&self.db, connector)
            {
                problem = Some(format!("{e:#}"));
            }
            all.push(Planned {
                needs_approval: matches!(action, Action::Send { .. } | Action::WriteOutside { .. }),
                action,
                problem,
            });
        }
        Ok(Some(all))
    }
}

/// The id and kind of a connector that is not revoked.
pub(crate) fn connector_of(db: &Connection, name: &str) -> Result<(i64, String)> {
    db.query_row(
        "SELECT id, kind FROM connectors WHERE name = ?1 AND revoked IS NULL",
        [name],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?
    .with_context(|| format!("{name} is not connected"))
}

/// Write into the folder of a workflow. The name was checked with the workflow.
fn write(home: &Path, workflow: i64, path: &str, text: &str) -> Result<()> {
    let mut at = home.to_path_buf();
    let whole = format!("automations/{workflow}/{path}");
    let (folders, name) = whole.rsplit_once('/').context("no file name")?;
    for part in folders.split('/') {
        at.push(part);
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut new = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut new, 0o700);
        match new.create(&at) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(e).with_context(|| format!("creating {}", at.display()));
            }
            _ => {}
        }
        // A link here would lead out of the folder.
        ensure!(
            at.symlink_metadata()?.is_dir(),
            "{} is not a folder",
            at.display()
        );
    }
    let new = at.join(format!(".{name}.new"));
    let _ = fs::remove_file(&new);
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(&new)
        .with_context(|| format!("writing {path}"))?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&new, at.join(name)).with_context(|| format!("writing {path}"))
}

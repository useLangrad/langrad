//! Runs a team: gives ready steps to the worker of their role, has every
//! output checked, and stops at the limits. Only this thread changes the
//! store; the workers have threads of their own and are watched from here.

use crate::{
    Budget, Checker, Output, Specialist, Task, Verdict,
    plan::{self, Crew, Member, Refusal, cut},
    store::{Approval, End, MOST_OUTPUT_BYTES, NONE, Privacy, Run, State, Step, Store, subject},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use policy::{Action, Gate};
use serde_json::json;
use std::{
    cell::Cell,
    collections::HashMap,
    fmt,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

/// How often to look for a stop and to say that this engine is alive
const LOOK: Duration = Duration::from_millis(500);

/// Writes plans. Its text is checked like that of any stranger.
pub trait Manager {
    /// False if using it sends the goal to another computer
    fn here(&self) -> bool;
    /// `brief` says what is wanted and in which form. The text of the output
    /// is the plan and `used` what it really took.
    fn propose(
        &self,
        brief: &str,
        complaint: Option<&str>,
        budget: Budget,
        stop: &dyn Fn() -> bool,
    ) -> Result<Output>;
}

/// Carries out the action of a step, such as writing the checked text into
/// the user's project. It is never repeated by itself, must end by itself,
/// and is only called after the gate has let it through.
pub trait Hands {
    fn perform(&self, run: &Run, action: Action, target: &str, text: &str) -> Result<()>;
}

/// An error of a specialist that knows what the attempt used. Without it, a
/// failed attempt counts as having used all the tokens and tool calls it got.
#[derive(Debug)]
pub struct Spent {
    pub used: Budget,
    pub why: String,
}

impl fmt::Display for Spent {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.why)
    }
}

impl std::error::Error for Spent {}

pub struct Worker<'a> {
    pub member: Member,
    pub does: &'a (dyn Specialist + Sync),
}

pub struct Team<'a> {
    pub workers: Vec<Worker<'a>>,
    pub checker: &'a (dyn Checker + Sync),
    pub hands: Option<&'a (dyn Hands + Sync)>,
}

impl Team<'_> {
    fn crew(&self) -> Crew {
        Crew {
            members: self.workers.iter().map(|w| w.member.clone()).collect(),
            acts: self.hands.is_some(),
        }
    }
}

/// For specialists: do something for a task if both the task and the gate
/// allow it. Refusals are recorded.
pub fn act<T>(
    gate: &Gate,
    task: &Task,
    action: Action,
    detail: &str,
    work: impl FnOnce() -> Result<T>,
) -> Result<T> {
    if !task.allowed.contains(&action) {
        refused(gate, action, detail);
        bail!("step {} may not {}", task.id, action.name());
    }
    gate.act(action, detail, work)
}

/// Record a refusal. No code is ever empty, so this never lets anything pass.
fn refused(gate: &Gate, action: Action, detail: &str) {
    let _ = gate.act_approved(action, detail, "", "", || Ok(()));
}

pub struct Engine<'a> {
    pub store: &'a Store,
    pub gate: &'a Gate,
    pub team: &'a Team<'a>,
    /// Seconds since 1970
    pub clock: &'a (dyn Fn() -> i64 + Sync),
}

enum Message {
    Checking(String),
    Done(String, End, Budget),
}

struct Active {
    step: Step,
    stop: std::sync::Arc<AtomicBool>,
}

impl Engine<'_> {
    fn now(&self) -> i64 {
        (self.clock)()
    }

    /// Ask the manager for a plan until one is accepted. After too many
    /// refused plans the run has failed.
    pub fn plan(&self, run: &str, manager: &dyn Manager) -> Result<()> {
        let mut complaint: Option<String> = None;
        loop {
            let r = self.store.run(run)?;
            ensure!(
                r.allowed.contains(&Action::AskModel),
                "this run may not ask a model, so it needs a plan from you"
            );
            ensure!(
                manager.here() || r.privacy == Privacy::Hybrid,
                "the manager is on another computer, but this run may not send anything away"
            );
            let Some(given) = self.store.before_planning(run, self.now())? else {
                let why = complaint.unwrap_or_else(|| "no tries or budget left".into());
                let text = format!("no usable plan: {why}");
                self.store.close(run, State::Failed, self.now(), &text)?;
                bail!("{text}");
            };
            let timer = Timer::new(self.clock, given);
            let looked = Cell::new(Instant::now());
            let over = Cell::new(false);
            let stop = || {
                if looked.get().elapsed() >= LOOK {
                    looked.set(Instant::now());
                    over.set(!matches!(self.store.run(run), Ok(r) if !r.state.is_final()));
                }
                over.get() || timer.over()
            };
            let brief = self.brief(&r)?;
            let detail = format!("plan for run {run}");
            let answer = self.gate.act(Action::AskModel, &detail, || {
                manager.propose(&brief, complaint.as_deref(), given, &stop)
            });
            let used = timer.used(&answer);
            self.store.after_planning(run, given, used)?;
            let problem = match answer {
                Err(e) => format!("{e:#}"),
                Ok(_) if timer.over() => "planning took too long".into(),
                Ok(_) if used.tokens > given.tokens || used.tool_calls > given.tool_calls => {
                    "planning used more than it was given".into()
                }
                Ok(o) => match self.accept(run, visible(&o.text))? {
                    Ok(()) => return Ok(()),
                    Err(r) => r.to_string(),
                },
            };
            complaint = Some(cut(&problem, 1000));
        }
    }

    /// Take a plan that is already written. The inner error says why it was
    /// refused; the refusal is recorded and the run can still get another.
    pub fn accept(&self, run: &str, plan: &str) -> Result<Result<(), Refusal>> {
        let crew = self.team.crew();
        let result = self.store.accept(run, plan, &crew, self.now())?;
        if let Err(r) = &result {
            self.record(run, r);
        }
        Ok(result)
    }

    fn record(&self, run: &str, r: &Refusal) {
        if let Some(action) = r.action {
            refused(self.gate, action, &cut(&format!("run {run}: {r}"), 1000));
        }
    }

    fn brief(&self, run: &Run) -> Result<String> {
        let used = self.store.used(&run.id)?;
        let workers: Vec<_> = self
            .team
            .workers
            .iter()
            .map(|w| {
                let tools = w.member.tools.iter().filter(|a| run.allowed.contains(a));
                json!({"role": w.member.role, "allowed": tools.map(|a| a.name()).collect::<Vec<_>>()})
            })
            .collect();
        Ok(serde_json::to_string_pretty(&json!({
            "task": "Split the goal into steps. Answer with one JSON object and nothing else.",
            "goal": run.goal,
            "workers": workers,
            "all steps together may use at most": {
                "seconds": run.budget.seconds.saturating_sub(used.seconds),
                "tokens": run.budget.tokens.saturating_sub(used.tokens),
                "tool_calls": run.budget.tool_calls.saturating_sub(used.tool_calls),
            },
            "most steps": plan::MOST_STEPS,
            "most steps side by side": plan::MOST_BESIDE,
            "form": {"steps": [{
                "id": "short-name",
                "role": "one of the workers",
                "goal": "what to do",
                "needs": ["names of steps whose results it reads"],
                "allowed": ["only what it must do"],
                "budget": {"seconds": 1, "tokens": 1, "tool_calls": 0},
                "attempts": 2,
            }]},
        }))?)
    }

    /// Work until the run is over, paused, or waits for the user, and return
    /// its state. Call it again after a yes, a resume or a restart.
    pub fn run(&self, id: &str) -> Result<State> {
        let crew = self.team.crew();
        self.store.check_crew(id, &crew)?;
        ensure!(
            !self.store.steps(id)?.is_empty(),
            "this run has no plan yet"
        );
        let me = self.store.new_owner()?;
        let mut active = HashMap::new();
        thread::scope(|scope| {
            let result = self.drive(id, &me, &crew, scope, &mut active);
            // The scope waits for the workers, also after an error.
            stop(&active);
            result
        })
    }

    fn drive<'s, 'e: 's>(
        &'e self,
        id: &str,
        me: &str,
        crew: &Crew,
        scope: &'s thread::Scope<'s, 'e>,
        active: &mut HashMap<String, Active>,
    ) -> Result<State> {
        let (tx, rx) = channel();
        loop {
            self.store.renew(id, me, self.now())?;
            self.store.tidy(id, self.now())?;
            if active.is_empty() {
                while let Some((step, approval)) = self.store.take_approved(id, me, self.now())? {
                    self.approved(id, me, crew, &step, &approval)?;
                }
            }
            while let Some(leased) = self.store.lease(id, me, self.now())? {
                let mut step = leased.step;
                if !self
                    .store
                    .advance(id, &mut step, State::Executing, self.now())?
                {
                    continue;
                }
                let worker = self
                    .team
                    .workers
                    .iter()
                    .find(|w| w.member.role == step.role)
                    .context("the worker of this step is not set up")?;
                let stop = std::sync::Arc::new(AtomicBool::new(false));
                let job = Job {
                    step: step.clone(),
                    inputs: leased.inputs,
                    does: worker.does,
                    checker: self.team.checker,
                    clock: self.clock,
                    stop: stop.clone(),
                };
                active.insert(step.id.clone(), Active { step, stop });
                let tx = tx.clone();
                scope.spawn(move || job.work(&tx));
            }

            let run = self.store.run(id)?;
            if run.state.is_final() {
                stop(active);
            }
            if active.is_empty() {
                let elsewhere = self.store.steps(id)?.iter().any(|s| {
                    matches!(s.state, State::Leased | State::Executing | State::Verifying)
                });
                if run.state.is_final() || run.paused || !elsewhere {
                    return Ok(run.state);
                }
            }
            match rx.recv_timeout(LOOK) {
                Ok(Message::Checking(name)) => {
                    let a = active.get_mut(&name).context("an unknown step")?;
                    self.store
                        .advance(id, &mut a.step, State::Verifying, self.now())?;
                }
                Ok(Message::Done(name, end, used)) => {
                    let a = active.remove(&name).context("an unknown step")?;
                    let end = self.then(id, me, &a.step, end);
                    let refusal = self
                        .store
                        .finish(id, &a.step, end, used, crew, self.now())?;
                    if let Some(r) = refusal {
                        self.record(id, &r);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => bail!("the workers are gone"),
            }
        }
    }

    /// Carry out an action that needs no yes as part of the attempt.
    fn then(&self, id: &str, me: &str, step: &Step, end: End) -> End {
        let (End::Passed(text), Some((name, target))) = (&end, &step.then) else {
            return end;
        };
        let Some(action) = plan::action(name).filter(|a| !a.needs_approval()) else {
            return end;
        };
        let done = self.store.run(id).and_then(|run| {
            ensure!(!run.state.is_final(), "the run is over");
            let detail = detail(&run, step, target);
            self.gate.act(action, &detail, || {
                self.perform(me, &run, action, target, text)
            })
        });
        match done {
            Ok(()) => end,
            Err(e) => End::Failed(format!("could not {name}: {e:#}")),
        }
    }

    fn approved(&self, id: &str, me: &str, crew: &Crew, step: &Step, a: &Approval) -> Result<()> {
        let began = Timer::new(self.clock, NONE);
        let done = (|| {
            let run = self.store.run(id)?;
            let (name, target) = step.then.as_ref().context("this step has no action")?;
            let action = plan::action(name).context("this version does not know the action")?;
            let text = step.output.as_deref().context("there is no output")?;
            // Made again from what will be done now, not from what was asked.
            let now = subject(&run, step)?;
            let detail = detail(&run, step, target);
            self.gate.act_approved(action, &detail, &now, &a.code, || {
                self.perform(me, &run, action, target, text)
            })
        })();
        let end = match done {
            Ok(()) => End::Acted,
            Err(e) => End::NotActed(format!("{e:#}")),
        };
        let used = Budget {
            seconds: began.seconds(),
            ..NONE
        };
        self.store.finish(id, step, end, used, crew, self.now())?;
        Ok(())
    }

    /// Runs beside this thread, which keeps saying that the engine is alive.
    fn perform(&self, me: &str, run: &Run, action: Action, target: &str, text: &str) -> Result<()> {
        let hands = self
            .team
            .hands
            .context("nothing is set up to carry out actions")?;
        thread::scope(|scope| {
            let (tx, rx) = channel();
            scope.spawn(move || {
                let _ = tx.send(caught(|| hands.perform(run, action, target, text)));
            });
            loop {
                match rx.recv_timeout(LOOK) {
                    Ok(result) => return result,
                    // If this fails the action goes on, and its end counts.
                    Err(RecvTimeoutError::Timeout) => {
                        let _ = self.store.renew(&run.id, me, self.now());
                    }
                    Err(RecvTimeoutError::Disconnected) => bail!("the action ended without a word"),
                }
            }
        })
    }
}

fn detail(run: &Run, step: &Step, target: &str) -> String {
    format!("run {} step {}: {}", run.id, step.id, cut(target, 300))
}

fn stop(active: &HashMap<String, Active>) {
    for a in active.values() {
        a.stop.store(true, Ordering::Relaxed);
    }
}

fn caught<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(anyhow!("it crashed")))
}

/// Small models write their thoughts first. They are neither kept nor shown.
fn visible(text: &str) -> &str {
    match text.trim_start().strip_prefix("<think>") {
        Some(rest) => rest
            .split_once("</think>")
            .map_or("", |(_, t)| t.trim_start()),
        None => text,
    }
}

struct Timer<'a> {
    clock: &'a (dyn Fn() -> i64 + Sync),
    began: i64,
    /// More exact than the clock, but stands still while the computer sleeps
    exact: Instant,
    given: Budget,
}

impl<'a> Timer<'a> {
    fn new(clock: &'a (dyn Fn() -> i64 + Sync), given: Budget) -> Self {
        Self {
            clock,
            began: clock(),
            exact: Instant::now(),
            given,
        }
    }

    fn by_clock(&self) -> u64 {
        u64::try_from((self.clock)().saturating_sub(self.began)).unwrap_or(0)
    }

    fn over(&self) -> bool {
        self.exact.elapsed().as_secs() >= self.given.seconds || self.by_clock() > self.given.seconds
    }

    /// Whole seconds, begun ones included
    fn seconds(&self) -> u64 {
        let exact = self.exact.elapsed().as_secs_f64().ceil() as u64;
        exact.max(self.by_clock())
    }

    fn used(&self, answer: &Result<Output>) -> Budget {
        let said = match answer {
            Ok(o) => o.used,
            Err(e) => e.downcast_ref::<Spent>().map_or(self.given, |s| s.used),
        };
        Budget {
            seconds: self.seconds(),
            ..said
        }
    }
}

/// One attempt at one step, on a thread of its own.
struct Job<'a> {
    step: Step,
    inputs: Vec<Output>,
    does: &'a (dyn Specialist + Sync),
    checker: &'a (dyn Checker + Sync),
    clock: &'a (dyn Fn() -> i64 + Sync),
    stop: std::sync::Arc<AtomicBool>,
}

impl Job<'_> {
    fn work(&self, tx: &Sender<Message>) {
        let step = &self.step;
        let timer = Timer::new(self.clock, step.given);
        let stop = || self.stop.load(Ordering::Relaxed) || timer.over();
        let task = Task {
            id: &step.id,
            role: step.role,
            goal: &step.goal,
            inputs: &self.inputs,
            complaint: step.complaint.as_deref(),
            allowed: &step.allowed,
            budget: step.given,
        };
        let answer = caught(|| self.does.work(&task, &stop));
        let mut used = timer.used(&answer);
        let end = self.judge(&task, answer, used, &timer, &stop, tx);
        used.seconds = timer.seconds();
        let _ = tx.send(Message::Done(step.id.clone(), end, used));
    }

    fn judge(
        &self,
        task: &Task,
        answer: Result<Output>,
        used: Budget,
        timer: &Timer,
        stop: &dyn Fn() -> bool,
        tx: &Sender<Message>,
    ) -> End {
        let given = task.budget;
        let late = || End::Failed(format!("it took longer than its {} seconds", given.seconds));
        let answer = match answer {
            _ if timer.over() => return late(),
            Err(e) => return End::Failed(format!("{e:#}")),
            Ok(o) => o,
        };
        if used.tokens > given.tokens || used.tool_calls > given.tool_calls {
            return End::Failed(format!(
                "it used {} tokens and {} tool calls, but had only {} and {}",
                used.tokens, used.tool_calls, given.tokens, given.tool_calls
            ));
        }
        let text = visible(&answer.text);
        if text.len() > MOST_OUTPUT_BYTES {
            return End::Failed("its output is longer than 256 KB".into());
        }
        if self.step.may_split && looks_like_a_plan(text) {
            return End::Split(text.into());
        }
        let output = Output {
            step: task.id.into(),
            text: text.into(),
            used,
        };
        let _ = tx.send(Message::Checking(task.id.into()));
        let verdict = caught(|| self.checker.check(task, &output, stop));
        if timer.over() {
            return late();
        }
        match verdict {
            Ok(Verdict::Pass) => End::Passed(output.text),
            Ok(Verdict::Fail(why)) => End::Failed(why),
            Err(e) => End::Failed(format!("it could not be checked: {e:#}")),
        }
    }
}

fn looks_like_a_plan(text: &str) -> bool {
    let body = text
        .trim_start()
        .trim_start_matches("```")
        .trim_start_matches("json")
        .trim_start();
    body.strip_prefix('{')
        .is_some_and(|b| b.trim_start().starts_with("\"steps\""))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

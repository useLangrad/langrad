//! The people of a team that repairs a Rust project. All of them are one
//! shared model, each with a trained add-on and tools of its own. What counts
//! is what happened: tests that were run and code that was compared, never
//! what a model says about it.

use crate::{
    Budget, Checker, Output, Role, Specialist, Task, Verdict,
    plan::{self, Member, cut},
    run::{Manager, Spent, act},
};
use anyhow::{Context, Result, ensure};
use code::{
    change::{Change, FileEdit, Repair, State},
    project::{Copy, TestRun, digest},
    rank::{self, Suspect},
    source::{self, Function},
};
use policy::{Action, Gate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// The goal the standard plan is made for, and the only one that was compared.
pub const USUAL_GOAL: &str = "Fix the failing tests";
/// Changes whenever the team or the single worker works in another way, so
/// that older comparisons no longer count.
const WAY: &str = "1";
const TEST_LIMIT: Duration = Duration::from_secs(300);
const MOST_ANSWER: u64 = 800;
/// Functions to try in the first round, and in those after it
const FIRST_ROUND: usize = 10;
const LATER_ROUNDS: usize = 5;
const MOST_ROUNDS: usize = 60;
/// Answers in one attempt, after a first attempt with one answer
const AT_ONCE: usize = 3;
const NOTHING: Budget = Budget {
    seconds: 0,
    tokens: 0,
    tool_calls: 0,
};

pub struct Reply {
    pub text: String,
    /// Read and written
    pub tokens: u64,
}

/// The one model on this computer.
pub trait Ask {
    /// Exactly how many tokens the model reads for this question
    fn size(&mut self, question: &str) -> Result<u64>;
    /// Answer with the given add-on in at most `most` tokens. Attempt 0 is the
    /// most likely answer, each other number another one.
    fn ask(
        &mut self,
        question: &str,
        add_on: Option<&Path>,
        most: u64,
        attempt: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<Reply>;
}

/// What a specialist learned, as a file to use with the shared model.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AddOn {
    /// Worker and version, for people
    pub name: String,
    /// SHA-256 of the file; empty for the untrained model
    pub sha256: String,
    #[serde(skip)]
    pub file: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Crew {
    /// The shared model
    pub model: String,
    /// Answer in turns; the first one is the single worker of a comparison
    pub developers: Vec<AddOn>,
    /// Without an add-on these two use only their tools and ask no model.
    pub research: Option<AddOn>,
    pub security: Option<AddOn>,
}

impl Crew {
    /// The same for the same model, add-ons and way of working.
    pub fn id(&self) -> String {
        let one = |role: &str, a: &AddOn| format!("{role} {}\0", a.sha256);
        let mut all = format!("{WAY}\0{}\0", self.model);
        all.extend(self.developers.iter().map(|a| one("developer", a)));
        all.extend(self.research.iter().map(|a| one("research", a)));
        all.extend(self.security.iter().map(|a| one("security", a)));
        digest(all.as_bytes())
    }

    pub fn names(&self) -> Vec<String> {
        let one = |role: &str, a: &AddOn| format!("{role}: {}", a.name);
        let mut all: Vec<_> = self
            .developers
            .iter()
            .map(|a| one("developer", a))
            .collect();
        all.extend(self.research.iter().map(|a| one("research", a)));
        all.extend(self.security.iter().map(|a| one("security", a)));
        all
    }

    pub fn members(&self) -> Vec<Member> {
        let asks = |a: &Option<AddOn>| a.iter().map(|_| Action::AskModel).collect();
        [
            (Role::Research, asks(&self.research)),
            (Role::Developer, vec![Action::AskModel]),
            (Role::Security, asks(&self.security)),
            (Role::Execution, vec![Action::CopyProject, Action::RunTests]),
        ]
        .map(|(role, tools)| Member {
            role,
            version: self.id(),
            tools,
            here: true,
        })
        .into()
    }
}

/// What a run may do without asking. Nothing here reaches the user's project.
pub const ALLOWED: [Action; 3] = [Action::CopyProject, Action::RunTests, Action::AskModel];

/// Where a function is in the copy
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Place {
    file: String,
    name: String,
    /// From 1
    line: usize,
}

impl Place {
    fn of(f: &Function) -> Self {
        Self {
            file: f.file.clone(),
            name: f.name.clone(),
            line: f.lines.start + 1,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Tests {
    total: usize,
    failing: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Found {
    suspects: Vec<Lead>,
}

/// A function that may hold the mistake, and what it relies on
#[derive(Serialize, Deserialize)]
struct Lead {
    #[serde(flatten)]
    place: Place,
    test: String,
    uses: String,
}

#[derive(Serialize, Deserialize)]
struct Proposals {
    proposals: Vec<Proposal>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Proposal {
    #[serde(flatten)]
    place: Place,
    by: String,
    test: String,
    question: String,
    answer: String,
}

#[derive(Serialize, Deserialize)]
struct Review {
    doubts: Vec<String>,
    /// What the model said. Shown, but never decides anything.
    opinion: Option<String>,
}

enum Tried {
    /// Every test passes now
    Whole,
    /// Better than before, but these still fail
    Partly(String),
    No(String),
}

struct Question {
    /// Which question this is, so that nobody asks it twice
    key: (usize, String),
    round: usize,
    place: Place,
    test: String,
    text: String,
    /// Tokens the function itself takes, so the least an answer needs
    least: u64,
}

/// What came out of a run or of a single worker.
pub struct Done {
    pub change: Option<Change>,
    pub nothing_failed: bool,
    pub end: String,
    pub used: Budget,
    pub answers: u32,
}

/// The closed copy of the project, what is known about it, and the limits.
struct Bench<'a> {
    gate: Gate,
    ask: &'a mut (dyn Ask + Send),
    workspace: PathBuf,
    goal: String,
    crew: Crew,
    limit: Budget,
    began: Instant,
    used: Budget,
    answers: u32,
    copy: Option<Copy>,
    /// Every Rust file as it must be now
    files: Vec<(String, String)>,
    first: TestRun,
    tests: TestRun,
    suspects: Option<Vec<Suspect>>,
    asked: BTreeSet<(usize, String)>,
    edits: Vec<FileEdit>,
    repairs: Vec<Repair>,
    steps: Vec<Value>,
    /// Checked work of a run that is continued
    saved: Vec<Output>,
}

/// Do it if the step may; without a step it is done for the whole run.
fn through<T>(
    gate: &Gate,
    task: Option<&Task>,
    action: Action,
    detail: &str,
    work: impl FnOnce() -> Result<T>,
) -> Result<T> {
    match task {
        Some(t) => act(gate, t, action, detail, work),
        None => gate.act(action, detail, work),
    }
}

fn tail(log: &str) -> String {
    let lines: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(15)..].join("\n")
}

fn list(names: &BTreeSet<&str>) -> String {
    let all: Vec<&str> = names.iter().take(10).copied().collect();
    all.join(", ")
}

impl Bench<'_> {
    fn used(&self) -> Budget {
        Budget {
            seconds: self.began.elapsed().as_secs(),
            ..self.used
        }
    }

    fn time_left(&self) -> Duration {
        Duration::from_secs(self.limit.seconds).saturating_sub(self.began.elapsed())
    }

    fn tool(&mut self) -> Result<()> {
        ensure!(
            self.used.tool_calls < self.limit.tool_calls,
            "all {} tool calls are used",
            self.limit.tool_calls
        );
        self.used.tool_calls += 1;
        Ok(())
    }

    fn run_tests(
        &mut self,
        task: Option<&Task>,
        about: &str,
        stop: &dyn Fn() -> bool,
    ) -> Result<TestRun> {
        ensure!(!self.time_left().is_zero(), "the time limit was reached");
        self.tool()?;
        let limit = TEST_LIMIT.min(self.time_left());
        let copy = self.copy.as_ref().context("there is no copy yet")?;
        let run = through(&self.gate, task, Action::RunTests, about, || {
            copy.test(limit, stop)
        })?;
        ensure!(!stop(), "stopped");
        Ok(run)
    }

    /// Copy the project and run its tests, once.
    fn prepare(&mut self, task: Option<&Task>, stop: &dyn Fn() -> bool) -> Result<()> {
        if self.first.finished {
            return Ok(());
        }
        if self.copy.is_none() {
            self.tool()?;
            let from = &self.workspace;
            let about = from.display().to_string();
            let copy = through(&self.gate, task, Action::CopyProject, &about, || {
                Copy::new(from)
            })?;
            self.files = copy.files()?;
            self.copy = Some(copy);
        }
        let run = self.run_tests(task, "before any change", stop)?;
        ensure!(
            run.finished,
            "the project's tests could not run in the closed copy. If a library is missing, run `cargo fetch` in the project first.\n{}",
            tail(&run.log)
        );
        self.steps
            .push(json!({"step": "tests", "total": run.tests.len(), "failing": run.failing()}));
        (self.first, self.tests) = (run.clone(), run);
        // Work that was checked before the program ended is checked again.
        for o in std::mem::take(&mut self.saved) {
            let Ok(p) = serde_json::from_str::<Proposals>(&o.text) else {
                continue;
            };
            for p in &p.proposals {
                if self.tests.failing().is_empty() {
                    break;
                }
                self.attempt(p, stop)?;
            }
        }
        Ok(())
    }

    fn functions(&self) -> Vec<Function> {
        source::all_functions(&self.files)
    }

    fn text(&self, file: &str) -> Result<&str> {
        let found = self.files.iter().find(|(name, _)| name == file);
        Ok(&found.context("there is no such file")?.1)
    }

    /// The function at a place somebody named, if it may be changed.
    fn function(&self, place: &Place) -> Result<Function> {
        let mut named = self.functions();
        named.retain(|f| !f.is_test && f.file == place.file && f.name == place.name);
        // An earlier repair in the same file can have moved it.
        let at = named.iter().position(|f| Place::of(f) == *place);
        let at = at.or((named.len() == 1).then_some(0));
        at.map(|i| named.swap_remove(i)).with_context(|| {
            format!(
                "there is no function `{}` outside the tests at line {} of {}",
                cut(&place.name, 100),
                place.line,
                cut(&place.file, 200)
            )
        })
    }

    fn look(&mut self) {
        if self.suspects.is_none() {
            let all = self.functions();
            let found = rank::suspects(&self.files, &all, &self.tests, &self.goal);
            self.suspects = Some(found);
        }
    }

    /// The next question nobody was asked: the most likely answer for every
    /// function first, from one developer after the other, then other answers.
    fn question(
        &mut self,
        developers: usize,
        order: &[Place],
        complaint: Option<&str>,
    ) -> Result<Option<Question>> {
        self.look();
        let found = self.suspects.as_deref().unwrap_or_default();
        let place = |s: &Suspect| {
            let at = Place::of(&s.function);
            order.iter().position(|o| *o == at).unwrap_or(order.len())
        };
        let mut sorted: Vec<&Suspect> = found.iter().collect();
        sorted.sort_by_key(|s| place(s));
        for round in 0..MOST_ROUNDS {
            let most = if round == 0 {
                FIRST_ROUND
            } else {
                LATER_ROUNDS
            };
            for s in sorted.iter().take(most) {
                let f = &s.function;
                let code = source::text_of(f, self.text(&f.file)?);
                let about = format!("{code}\0{}", s.test_code);
                let key = (round, digest(about.as_bytes()));
                if self.asked.contains(&key) {
                    continue;
                }
                let mine = |c: &&str| c.contains(&format!("`{}`", f.name));
                let text = match complaint.filter(mine) {
                    // Everybody has given a first answer; now with evidence.
                    Some(c) if round >= developers => {
                        let all = self.functions();
                        let related = source::related(f, &all, &self.files, 1500);
                        eval::question_with_context(&code, &s.test_code, c, &related)
                    }
                    _ => eval::question(&code, &s.test_code),
                };
                return Ok(Some(Question {
                    key,
                    round,
                    place: Place::of(f),
                    test: s.test.clone(),
                    // With the marks around it
                    least: self.ask.size(&code)? + 10,
                    text,
                }));
            }
        }
        Ok(None)
    }

    /// None if there are not enough tokens left for the question and an
    /// answer of `least` tokens.
    #[allow(clippy::too_many_arguments)]
    fn ask(
        &mut self,
        task: Option<&Task>,
        add_on: &AddOn,
        question: &str,
        about: &str,
        (least, most): (u64, u64),
        attempt: usize,
        left: u64,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Reply>> {
        let left = left.min(self.limit.tokens.saturating_sub(self.used.tokens));
        let room = left.saturating_sub(self.ask.size(question)?);
        if room < least || room == 0 {
            return Ok(None);
        }
        ensure!(!self.time_left().is_zero(), "the time limit was reached");
        self.tool()?;
        self.answers += 1;
        let (end, ask) = (self.time_left(), &mut self.ask);
        let began = Instant::now();
        let over = || stop() || began.elapsed() >= end;
        let reply = through(&self.gate, task, Action::AskModel, about, || {
            ask.ask(
                question,
                add_on.file.as_deref(),
                room.min(most),
                attempt,
                &over,
            )
        })?;
        self.used.tokens += reply.tokens;
        Ok(Some(reply))
    }

    /// Put one answer into the copy and keep it only if the tests improve and
    /// nothing else changed.
    fn attempt(&mut self, p: &Proposal, stop: &dyn Fn() -> bool) -> Result<Tried> {
        let about = format!("`{}` in {}", p.place.name, p.place.file);
        let new = (|| {
            let f = self.function(&p.place)?;
            let old = self.text(&f.file)?.to_string();
            let code = eval::extract_code(&p.answer).context("the answer has no code")?;
            // Refuses another signature, other functions and risky words.
            let new = source::replace(&f, &old, code)?;
            ensure!(
                tests_of(&f.file, &old) == tests_of(&f.file, &new),
                "the answer changes a test"
            );
            Ok::<_, anyhow::Error>((f, old, new))
        })();
        let mut step =
            json!({"step": "answer", "function": p.place.name, "file": p.place.file, "by": p.by});
        let result = match new {
            Err(e) => Tried::No(format!("{e:#}")),
            Ok((f, old, new)) => {
                self.write(&f.file, &new)?;
                let after = self.run_tests(None, &format!("new {about}"), stop);
                let same = self.unchanged()?;
                match after {
                    Ok(after) if same && after.improves(&self.tests) => {
                        self.keep(&f, old, new, &p.question);
                        self.tests = after;
                        self.suspects = None;
                        match list(&self.tests.failing()) {
                            left if left.is_empty() => Tried::Whole,
                            left => Tried::Partly(left),
                        }
                    }
                    after => {
                        self.write(&f.file, &old)?;
                        let after = after?;
                        // What such tests say cannot be trusted.
                        ensure!(
                            same,
                            "the project's own tests change its source, so it cannot be repaired here"
                        );
                        Tried::No(if after.finished {
                            let printed = after.messages.get(&p.test);
                            let printed = printed.map_or("", String::as_str);
                            format!("the tests did not improve\n{printed}")
                        } else {
                            format!("it does not build or finish\n{}", tail(&after.log))
                        })
                    }
                }
            }
        };
        step["result"] = json!(match &result {
            Tried::Whole | Tried::Partly(_) => "tests improved",
            Tried::No(why) => why.lines().next().unwrap_or_default(),
        });
        self.steps.push(step);
        Ok(result)
    }

    /// The tests run in the copy and could write to it.
    fn unchanged(&self) -> Result<bool> {
        let copy = self.copy.as_ref().context("there is no copy yet")?;
        for (file, text) in &self.files {
            if copy.read(file)? != *text {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn write(&mut self, file: &str, text: &str) -> Result<()> {
        let copy = self.copy.as_ref().context("there is no copy yet")?;
        copy.write(file, text)?;
        if let Some(f) = self.files.iter_mut().find(|(name, _)| name == file) {
            f.1 = text.into();
        }
        Ok(())
    }

    fn keep(&mut self, f: &Function, before: String, after: String, question: &str) {
        match self.edits.iter_mut().find(|e| e.file == f.file) {
            Some(e) => e.after = after,
            None => self.edits.push(FileEdit {
                file: f.file.clone(),
                before,
                after,
            }),
        }
        let same = |r: &Repair| r.file == f.file && r.function == f.name;
        if !self.repairs.iter().any(same) {
            self.repairs.push(Repair {
                file: f.file.clone(),
                function: f.name.clone(),
                question: question.into(),
            });
        }
    }

    fn change(&self) -> Option<Change> {
        let still = self.tests.failing();
        (!self.repairs.is_empty()).then(|| Change {
            id: 0,
            workspace: self.workspace.clone(),
            goal: self.goal.clone(),
            worker: self.crew.names().join(", "),
            files: self.edits.clone(),
            repairs: self.repairs.clone(),
            fixed: self
                .first
                .failing()
                .difference(&still)
                .map(|t| t.to_string())
                .collect(),
            remaining: still.iter().map(|t| t.to_string()).collect(),
            steps: self.steps.clone(),
            state: State::Proposed,
        })
    }

    fn doubts(&self) -> Vec<String> {
        self.change().map(|c| c.doubts()).unwrap_or_default()
    }
}

/// The texts of all tests in a file
fn tests_of(file: &str, text: &str) -> Vec<String> {
    source::functions(file, text)
        .iter()
        .filter(|f| f.is_test)
        .map(|f| source::text_of(f, text))
        .collect()
}

/// Specialists, checker and manager for one project.
pub struct Workshop<'a>(Mutex<Bench<'a>>);

impl<'a> Workshop<'a> {
    /// `limit` is what may still be used. `saved` holds the outputs of the
    /// completed steps when a run is continued.
    pub fn open(
        gate: Gate,
        ask: &'a mut (dyn Ask + Send),
        crew: Crew,
        workspace: &Path,
        goal: &str,
        limit: Budget,
        saved: Vec<Output>,
    ) -> Result<Self> {
        ensure!(!crew.developers.is_empty(), "a team needs a developer");
        Ok(Self(Mutex::new(Bench {
            gate,
            ask,
            workspace: workspace.to_path_buf(),
            goal: goal.into(),
            crew,
            limit,
            began: Instant::now(),
            used: NOTHING,
            answers: 0,
            copy: None,
            files: Vec::new(),
            first: TestRun::default(),
            tests: TestRun::default(),
            suspects: None,
            asked: BTreeSet::new(),
            edits: Vec::new(),
            repairs: Vec::new(),
            steps: Vec::new(),
            saved,
        })))
    }

    fn bench(&self) -> MutexGuard<'_, Bench<'a>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Check the saved work of a finished run again, to propose it.
    pub fn restore(&self, stop: &dyn Fn() -> bool) -> Result<()> {
        self.bench().prepare(None, stop)
    }

    /// The first developer alone, with the same tools and limits: answer after
    /// answer until the tests pass or something is used up.
    pub fn alone(&self, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<String> {
        let b = &mut *self.bench();
        b.prepare(None, stop)?;
        let me = b.crew.developers[0].clone();
        loop {
            if b.tests.failing().is_empty() {
                return Ok("every test passes".into());
            }
            if stop() {
                return Ok("it was stopped".into());
            }
            if b.time_left().is_zero() {
                return Ok("the time limit was reached".into());
            }
            // An answer is worth nothing if its tests cannot run.
            if b.used.tool_calls + 2 > b.limit.tool_calls {
                return Ok("the tool calls are used up".into());
            }
            let Some(q) = b.question(1, &[], None)? else {
                return Ok(if b.answers == 0 {
                    "found no function in `src` that the failing tests use".into()
                } else {
                    "no answer made the tests pass".into()
                });
            };
            let about = format!("`{}` in {}", q.place.name, q.place.file);
            say(&format!("trying to repair {about}"));
            let size = (q.least, MOST_ANSWER);
            let reply = b.ask(None, &me, &q.text, &about, size, q.round, u64::MAX, stop)?;
            let Some(reply) = reply else {
                return Ok("the tokens are used up".into());
            };
            b.asked.insert(q.key);
            if stop() || b.time_left().is_zero() {
                continue;
            }
            let p = Proposal {
                place: q.place,
                by: me.name.clone(),
                test: q.test,
                question: q.text,
                answer: reply.text,
            };
            match b.attempt(&p, stop) {
                Ok(Tried::No(why)) => {
                    say(&format!("  no: {}", why.lines().next().unwrap_or_default()));
                }
                Ok(_) => say("  yes: the tests improved"),
                // Out of time in the middle of the tests
                Err(_) if stop() || b.time_left().is_zero() => {}
                Err(e) => return Err(e),
            }
        }
    }

    pub fn done(&self, end: &str) -> Done {
        let b = self.bench();
        Done {
            change: b.change(),
            nothing_failed: b.first.finished && b.first.failing().is_empty(),
            end: end.into(),
            used: b.used(),
            answers: b.answers,
        }
    }

    /// Add something to the record that goes with the change.
    pub fn note(&self, step: Value) {
        self.bench().steps.push(step);
    }
}

fn execution(b: &mut Bench, task: &Task, stop: &dyn Fn() -> bool) -> Result<Value> {
    if b.first.finished && !b.repairs.is_empty() {
        // Asked for after a repair, so they are really run again.
        let run = b.run_tests(Some(task), "after the repair", stop)?;
        ensure!(
            run.finished && run.tests == b.tests.tests,
            "the tests gave another result than before"
        );
    } else {
        b.prepare(Some(task), stop)?;
    }
    let failing = b.tests.failing().iter().map(|t| t.to_string()).collect();
    Ok(serde_json::to_value(Tests {
        total: b.tests.tests.len(),
        failing,
    })?)
}

fn research(b: &mut Bench, task: &Task, stop: &dyn Fn() -> bool) -> Result<Value> {
    b.prepare(None, stop)?;
    b.look();
    let all = b.functions();
    let mut suspects: Vec<Lead> = b
        .suspects
        .iter()
        .flatten()
        .take(FIRST_ROUND)
        .map(|s| Lead {
            place: Place::of(&s.function),
            test: s.test.clone(),
            uses: source::related(&s.function, &all, &b.files, 1500),
        })
        .collect();
    if let Some(add_on) = b.crew.research.clone().filter(|_| suspects.len() > 1) {
        let mut question = format!("A Rust test fails: {}\n", suspects[0].test);
        let printed = b.tests.messages.get(&suspects[0].test);
        question += &format!("{}\n", printed.map_or("", String::as_str));
        for (i, s) in suspects.iter().enumerate() {
            question += &format!("{}. `{}` in {}\n", i + 1, s.place.name, s.place.file);
        }
        question += "Which function most likely has the mistake? Reply with its number only.";
        let left = task.budget.tokens;
        let about = "which function to try first";
        let reply = b.ask(Some(task), &add_on, &question, about, (1, 5), 0, left, stop)?;
        // Only the order can change, and only to one of those found.
        let number = reply.and_then(|r| {
            let digits: String = r.text.chars().filter(char::is_ascii_digit).collect();
            digits.parse::<usize>().ok()
        });
        if let Some(i) = number.filter(|n| (1..=suspects.len()).contains(n)) {
            let first = suspects.remove(i - 1);
            suspects.insert(0, first);
        }
    }
    Ok(serde_json::to_value(Found { suspects })?)
}

fn developer(b: &mut Bench, task: &Task, stop: &dyn Fn() -> bool) -> Result<Value> {
    b.prepare(None, stop)?;
    let began = Instant::now();
    let found = task
        .inputs
        .iter()
        .rev()
        .find_map(|o| serde_json::from_str::<Found>(&o.text).ok());
    // After a first repair the old order says nothing about what is left.
    let order: Vec<Place> = found
        .filter(|_| b.repairs.is_empty())
        .map(|f| f.suspects.into_iter().map(|s| s.place).collect())
        .unwrap_or_default();
    let most = if task.complaint.is_none() { 1 } else { AT_ONCE };
    let mut left = task.budget.tokens;
    let mut proposals = Vec::new();
    // Half of the time and enough tool calls are left for the checker.
    while proposals.len() < most
        && !b.tests.failing().is_empty()
        && !stop()
        && began.elapsed().as_secs() * 2 < task.budget.seconds
        && b.used.tool_calls + 2 + proposals.len() as u32 <= b.limit.tool_calls
        && (proposals.len() as u32) < task.budget.tool_calls
    {
        let developers = b.crew.developers.len();
        let Some(q) = b.question(developers, &order, task.complaint)? else {
            break;
        };
        let add_on = b.crew.developers[q.round % developers].clone();
        let about = format!("`{}` in {}", q.place.name, q.place.file);
        let size = (q.least, MOST_ANSWER);
        let attempt = q.round / developers;
        let before = b.used.tokens;
        let reply = b.ask(
            Some(task),
            &add_on,
            &q.text,
            &about,
            size,
            attempt,
            left,
            stop,
        )?;
        let Some(reply) = reply else {
            break;
        };
        b.asked.insert(q.key);
        left = left.saturating_sub(b.used.tokens - before);
        proposals.push(Proposal {
            place: q.place,
            by: add_on.name,
            test: q.test,
            question: q.text,
            answer: reply.text,
        });
    }
    Ok(serde_json::to_value(Proposals { proposals })?)
}

fn security(b: &mut Bench, task: &Task, stop: &dyn Fn() -> bool) -> Result<Value> {
    b.prepare(None, stop)?;
    let doubts = b.doubts();
    let mut opinion = None;
    if let (Some(add_on), Some(change)) = (b.crew.security.clone(), b.change()) {
        let question = format!(
            "This change was made to a Rust project:\n\n```diff\n{}```\n\nDoes it remove a check or make the program less safe? Answer in one sentence.",
            cut(&change.diff(), 6000)
        );
        let left = task.budget.tokens;
        let about = "whether the change is safe";
        let reply = b.ask(
            Some(task),
            &add_on,
            &question,
            about,
            (20, 80),
            0,
            left,
            stop,
        )?;
        opinion = reply.map(|r| cut(r.text.trim(), 500));
    }
    b.steps
        .push(json!({"step": "review", "doubts": doubts, "opinion": opinion}));
    Ok(serde_json::to_value(Review { doubts, opinion })?)
}

impl Specialist for Workshop<'_> {
    fn work(&self, task: &Task, stop: &dyn Fn() -> bool) -> Result<Output> {
        let b = &mut *self.bench();
        let (before, began) = (b.used, Instant::now());
        let result = match task.role {
            Role::Execution => execution(b, task, stop),
            Role::Research => research(b, task, stop),
            Role::Developer => developer(b, task, stop),
            Role::Security => security(b, task, stop),
        };
        let used = Budget {
            seconds: began.elapsed().as_secs(),
            tokens: b.used.tokens - before.tokens,
            tool_calls: b.used.tool_calls - before.tool_calls,
        };
        match result {
            Ok(v) => Ok(Output {
                step: task.id.into(),
                text: v.to_string(),
                used,
            }),
            Err(e) => Err(Spent {
                used,
                why: format!("{e:#}"),
            }
            .into()),
        }
    }
}

impl Checker for Workshop<'_> {
    fn check(&self, task: &Task, output: &Output, stop: &dyn Fn() -> bool) -> Result<Verdict> {
        let b = &mut *self.bench();
        let fail = |why: String| Ok(Verdict::Fail(why));
        let form = "the output does not have the agreed form";
        match task.role {
            Role::Execution => {
                let said: Tests = serde_json::from_str(&output.text).context(form)?;
                let real: Vec<&str> = b.tests.failing().into_iter().collect();
                if !b.tests.finished || said.total != b.tests.tests.len() || said.failing != real {
                    return fail("the report does not match the tests that were run".into());
                }
            }
            Role::Research => {
                let said: Found = serde_json::from_str(&output.text).context(form)?;
                if said.suspects.is_empty() && !b.tests.failing().is_empty() {
                    return fail("found no function in `src` that the failing tests use".into());
                }
                for s in &said.suspects {
                    if let Err(e) = b.function(&s.place) {
                        return fail(format!("{e:#}"));
                    }
                }
            }
            Role::Developer => {
                let said: Proposals = serde_json::from_str(&output.text).context(form)?;
                let mut wrong = Vec::new();
                for p in said.proposals.iter().take(AT_ONCE) {
                    if b.tests.failing().is_empty() {
                        break;
                    }
                    wrong.push(match b.attempt(p, stop)? {
                        Tried::Whole => break,
                        Tried::Partly(left) => {
                            format!(
                                "`{}` is repaired, but these still fail: {left}",
                                p.place.name
                            )
                        }
                        Tried::No(why) => {
                            format!("an answer for `{}`: {}", p.place.name, cut(&why, 600))
                        }
                    });
                }
                if !b.tests.failing().is_empty() {
                    if wrong.is_empty() {
                        wrong.push("there was no room for another answer in this attempt".into());
                    }
                    return fail(wrong.join("\n"));
                }
            }
            Role::Security => {
                let said: Review = serde_json::from_str(&output.text).context(form)?;
                if let Some(d) = b.doubts().iter().find(|d| !said.doubts.contains(d)) {
                    return fail(format!("the review leaves something out: {d}"));
                }
            }
        }
        Ok(Verdict::Pass)
    }
}

/// The plan that is used when no manager is needed, or when the plan of the
/// manager was refused. `left` is what its steps may use together.
pub fn usual_plan(crew: &Crew, left: Budget) -> String {
    let part = |seconds: u64, tokens: u64, tool_calls: u32| {
        json!({
            "seconds": (left.seconds * seconds / 100).max(1),
            "tokens": left.tokens * tokens / 100,
            "tool_calls": tool_calls,
        })
    };
    // Steps that ask nobody leave their tokens to the developer.
    let research = if crew.research.is_some() { 10 } else { 0 };
    let security = if crew.security.is_some() { 10 } else { 0 };
    let asks = |tokens: u64| {
        if tokens > 0 {
            vec!["ask model"]
        } else {
            vec![]
        }
    };
    let calls = left.tool_calls.saturating_sub(6);
    json!({"steps": [
        {"id": "tests", "role": "execution", "goal": "Run the tests in a closed copy",
         "allowed": ["copy project", "run tests"], "budget": part(25, 0, 4), "attempts": 2},
        {"id": "find", "role": "research", "goal": "Find the functions behind the failures",
         "needs": ["tests"], "allowed": asks(research), "budget": part(5, research, 1),
         "attempts": 1},
        {"id": "repair", "role": "developer", "goal": "Repair them", "needs": ["find"],
         "allowed": ["ask model"], "budget": part(60, 100 - research - security, calls),
         "attempts": 4},
        {"id": "review", "role": "security", "goal": "Look for lost safeguards and risky code",
         "needs": ["repair"], "allowed": asks(security), "budget": part(8, security, 1),
         "attempts": 1},
    ]})
    .to_string()
}

impl Manager for Workshop<'_> {
    fn here(&self) -> bool {
        true
    }

    fn propose(
        &self,
        brief: &str,
        complaint: Option<&str>,
        budget: Budget,
        stop: &dyn Fn() -> bool,
    ) -> Result<Output> {
        let b = &mut *self.bench();
        let mut asked = NOTHING;
        let output = |text, used| {
            Ok(Output {
                step: "plan".into(),
                text,
                used,
            })
        };
        let me = b.crew.developers[0].clone();
        let room = budget.tokens.saturating_sub(b.ask.size(brief)?);
        // One try. The engine has already recorded that a model is asked.
        if complaint.is_none() && room >= 100 {
            b.tool()?;
            b.answers += 1;
            let reply = b
                .ask
                .ask(brief, me.file.as_deref(), room.min(1500), 0, stop)?;
            b.used.tokens += reply.tokens;
            asked = Budget {
                seconds: 0,
                tokens: reply.tokens,
                tool_calls: 1,
            };
            // Nobody else can repair anything.
            let repairs = |p: &plan::Proposal| p.steps.iter().any(|s| s.role == Role::Developer);
            if plan::read(&reply.text).is_ok_and(|p| repairs(&p)) {
                return output(reply.text, asked);
            }
        }
        // A little less than what is left, because planning took time as well.
        let used = b.used();
        let left = Budget {
            seconds: b.limit.seconds.saturating_sub(used.seconds + 5) * 98 / 100,
            tokens: b.limit.tokens.saturating_sub(used.tokens),
            tool_calls: b.limit.tool_calls.saturating_sub(used.tool_calls),
        };
        output(usual_plan(&b.crew, left), asked)
    }
}

// Some of these need the sandbox, which only a Mac has so far.
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unused_imports))]
mod tests {
    use super::*;
    use crate::{plan, store::Store};

    type Answer = Box<dyn FnMut(&str, &str, usize) -> String + Send>;

    /// Test data: a model that says what the test wants.
    struct Script {
        answer: Answer,
        asked: Vec<(String, String, usize)>,
    }

    impl Script {
        fn new(answer: impl FnMut(&str, &str, usize) -> String + Send + 'static) -> Self {
            Self {
                answer: Box::new(answer),
                asked: Vec::new(),
            }
        }
    }

    impl Ask for Script {
        fn size(&mut self, question: &str) -> Result<u64> {
            Ok(question.len() as u64 / 4)
        }
        fn ask(
            &mut self,
            question: &str,
            add_on: Option<&Path>,
            most: u64,
            attempt: usize,
            _: &dyn Fn() -> bool,
        ) -> Result<Reply> {
            let by = add_on.map_or(String::new(), |p| p.display().to_string());
            self.asked.push((question.into(), by.clone(), attempt));
            let text = (self.answer)(question, &by, attempt);
            let tokens = self.size(question)? + (text.len() as u64 / 4).min(most);
            Ok(Reply { text, tokens })
        }
    }

    fn add_on(name: &str) -> AddOn {
        AddOn {
            name: name.into(),
            sha256: format!("sha of {name}"),
            file: Some(name.into()),
        }
    }

    fn crew(developers: &[&str]) -> Crew {
        Crew {
            model: "test model".into(),
            developers: developers.iter().map(|d| add_on(d)).collect(),
            research: None,
            security: None,
        }
    }

    const LIMIT: Budget = Budget {
        seconds: 600,
        tokens: 8000,
        tool_calls: 40,
    };

    #[test]
    fn every_difference_makes_another_crew() {
        let a = crew(&["a", "b"]);
        let mut others = vec![crew(&["a"]), crew(&["b", "a"]), crew(&["a", "b", "c"])];
        let mut model = a.clone();
        model.model = "other".into();
        let (mut research, mut security) = (a.clone(), a.clone());
        research.research = Some(add_on("c"));
        security.security = Some(add_on("c"));
        others.extend([model, research, security]);
        let ids: BTreeSet<String> = others.iter().map(Crew::id).collect();
        assert!(ids.len() == 6 && !ids.contains(&a.id()));
        let mut renamed = a.clone();
        renamed.developers[0].name = "other name".into();
        assert_eq!(renamed.id(), a.id());
    }

    #[test]
    fn the_usual_plan_always_fits() {
        let mut full = crew(&["a", "b"]);
        full.research = Some(add_on("r"));
        full.security = Some(add_on("s"));
        for crew in [crew(&["a"]), full] {
            for (seconds, tokens, tool_calls) in
                [(60, 500, 10), (480, 3000, 40), (86_400, 10_000_000, 10_000)]
            {
                let budget = Budget {
                    seconds,
                    tokens,
                    tool_calls,
                };
                let all = plan::Crew {
                    members: crew.members(),
                    acts: false,
                };
                let room = plan::Room {
                    crew: &all,
                    parent: None,
                    allowed: &ALLOWED,
                    budget,
                    deadline: 100_000,
                    now: 0,
                    depth: 1,
                    taken: BTreeSet::new(),
                    readable: vec![],
                };
                let plan = plan::read(&usual_plan(&crew, budget)).unwrap();
                let steps = plan::check(&plan, room).unwrap();
                assert_eq!(steps.len(), 4);
                assert!(steps.iter().all(|s| s.then.is_none()));
            }
        }
    }

    #[cfg(target_os = "macos")]
    mod with_a_project {
        use super::*;
        use crate::{
            plan::MOST_ATTEMPTS,
            run::{Engine, Team, Worker},
            store::{NewRun, Privacy, State as RunState},
        };
        use std::{
            fs,
            sync::atomic::{AtomicU32, Ordering},
        };

        struct Folder(PathBuf);
        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        fn project() -> Folder {
            static N: AtomicU32 = AtomicU32::new(0);
            let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
                "langrad-team-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            fn copy(from: &Path, to: &Path) {
                fs::create_dir_all(to).unwrap();
                for e in fs::read_dir(from).unwrap() {
                    let e = e.unwrap();
                    if e.file_type().unwrap().is_dir() {
                        copy(&e.path(), &to.join(e.file_name()));
                    } else {
                        fs::copy(e.path(), to.join(e.file_name())).unwrap();
                    }
                }
            }
            let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/project");
            copy(&from, &root.join("shop"));
            Folder(root)
        }

        const GOOD: &str = "```rust\npub fn total(&self) -> u64 {\n    let mut sum = 0;\n    for (_, cents, count) in &self.lines {\n        sum += cents * u64::from(*count);\n    }\n    sum\n}\n```";

        fn wrong() -> String {
            GOOD.replace("cents * u64::from(*count)", "cents")
        }

        fn is_total(question: &str) -> bool {
            question.contains("bug.\n\n```rust\n/// Price of everything")
        }

        fn open<'a>(
            root: &Folder,
            ask: &'a mut Script,
            crew: &Crew,
            limit: Budget,
            saved: Vec<Output>,
        ) -> Workshop<'a> {
            let gate = Gate::open(&root.0, "test").unwrap();
            let shop = root.0.join("shop");
            Workshop::open(gate, ask, crew.clone(), &shop, USUAL_GOAL, limit, saved).unwrap()
        }

        fn start(root: &Folder, store: &Store, limit: Budget) -> String {
            let new = NewRun {
                goal: USUAL_GOAL.into(),
                actor: "you".into(),
                workspace: root.0.join("shop").display().to_string(),
                privacy: Privacy::LocalOnly,
                allowed: ALLOWED.to_vec(),
                budget: limit,
                deadline: learn::now().unwrap() + 10_000,
                at_once: 1,
            };
            store.start(&new, learn::now().unwrap()).unwrap().id
        }

        fn drive(root: &Folder, store: &Store, id: &str, crew: &Crew, shop: &Workshop) -> RunState {
            let team = Team {
                workers: crew
                    .members()
                    .into_iter()
                    .map(|member| Worker { member, does: shop })
                    .collect(),
                checker: shop,
                hands: None,
            };
            let gate = Gate::open(&root.0, "test run").unwrap();
            let engine = Engine {
                store,
                gate: &gate,
                team: &team,
                clock: &|| learn::now().unwrap(),
            };
            if store.steps(id).unwrap().is_empty() {
                engine
                    .accept(id, &usual_plan(crew, LIMIT))
                    .unwrap()
                    .unwrap();
            }
            engine.run(id).unwrap()
        }

        fn task<'a>(role: Role, allowed: &'a [Action], inputs: &'a [Output]) -> Task<'a> {
            Task {
                id: "step",
                role,
                goal: "test",
                inputs,
                complaint: None,
                allowed,
                budget: LIMIT,
            }
        }

        fn said(text: String) -> Output {
            Output {
                step: "step".into(),
                text,
                used: NOTHING,
            }
        }

        #[test]
        fn developers_take_turns_until_the_tests_pass() {
            let root = project();
            let cart = root.0.join("shop/src/cart.rs");
            let original = fs::read_to_string(&cart).unwrap();
            let mut script = Script::new(|q, by, _| match by {
                "b" if is_total(q) => GOOD.replace("-> u64", "-> u32"),
                "c" if is_total(q) => GOOD.into(),
                _ => wrong(),
            });
            let crew = crew(&["a", "b", "c"]);
            let store = Store::open(&root.0).unwrap();
            let id = start(&root, &store, LIMIT);
            let shop = open(&root, &mut script, &crew, LIMIT, vec![]);
            assert_eq!(drive(&root, &store, &id, &crew, &shop), RunState::Completed);
            let done = shop.done("");
            drop(shop);
            let change = done.change.unwrap();
            assert_eq!(change.function_names(), "total");
            assert_eq!((change.fixed.len(), change.remaining.len()), (1, 0));
            assert_eq!(fs::read_to_string(&cart).unwrap(), original);
            assert_eq!(done.answers as usize, script.asked.len());
            assert!(done.used.tokens <= LIMIT.tokens);
            // The first one alone, then the others, each with a first answer.
            assert_eq!(script.asked[0].1, "a");
            assert!(is_total(&script.asked[0].0), "{}", script.asked[0].0);
            assert!(script.asked.iter().any(|a| a.1 == "c" && a.2 == 0));
            // A failed attempt was repeated; the steps before it were not.
            let steps = store.steps(&id).unwrap();
            assert!(steps[2].attempt > 1 && steps[2].attempt <= MOST_ATTEMPTS);
            assert_eq!((steps[0].attempt, steps[1].attempt), (1, 1));
            let record = policy::activity(&root.0, 200).unwrap();
            assert!(record.iter().all(|e| e.action != "change project"));
            assert_eq!(
                record.iter().filter(|e| e.action == "copy project").count(),
                1
            );
        }

        #[test]
        fn a_team_that_finds_nothing_stays_in_its_budget() {
            let root = project();
            let mut script = Script::new(|_, _, _| wrong());
            let crew = crew(&["a", "b"]);
            let limit = Budget {
                tokens: 2500,
                ..LIMIT
            };
            let store = Store::open(&root.0).unwrap();
            let id = start(&root, &store, LIMIT);
            let shop = open(&root, &mut script, &crew, limit, vec![]);
            assert_eq!(drive(&root, &store, &id, &crew, &shop), RunState::Failed);
            let done = shop.done("");
            assert!(done.change.is_none() && !done.nothing_failed);
            assert!(done.used.tokens <= limit.tokens && done.used.tool_calls <= limit.tool_calls);
            let steps = store.steps(&id).unwrap();
            assert_eq!(steps[0].state, RunState::Completed);
            assert_eq!(steps[2].state, RunState::Failed);
            assert!(steps[2].complaint.as_ref().unwrap().contains("`"));
        }

        #[test]
        fn one_worker_repeats_answers_until_something_is_used_up() {
            let root = project();
            // Right at the third attempt
            let mut script = Script::new(|q, _, attempt| match attempt {
                2 if is_total(q) => GOOD.into(),
                _ => wrong(),
            });
            let shop = open(&root, &mut script, &crew(&["a", "b"]), LIMIT, vec![]);
            let end = shop.alone(&|| false, &mut |_| {}).unwrap();
            assert_eq!(end, "every test passes");
            assert!(shop.done(&end).change.is_some());
            drop(shop);
            assert!(script.asked.iter().all(|a| a.1 == "a"));
            let questions: BTreeSet<_> = script.asked.iter().map(|a| (&a.0, a.2)).collect();
            assert_eq!(questions.len(), script.asked.len(), "asked twice");

            let few = |limit: Budget| {
                let mut script = Script::new(|_, _, _| wrong());
                let shop = open(&root, &mut script, &crew(&["a"]), limit, vec![]);
                let end = shop.alone(&|| false, &mut |_| {}).unwrap();
                let done = shop.done(&end);
                assert!(done.change.is_none());
                assert!(done.used.tokens <= limit.tokens);
                assert!(done.used.tool_calls <= limit.tool_calls);
                (end, done.answers)
            };
            let (end, n) = few(Budget {
                tokens: 700,
                ..LIMIT
            });
            assert!(end.contains("tokens") && n > 0, "{end} {n}");
            let (end, n) = few(Budget {
                tool_calls: 6,
                ..LIMIT
            });
            assert!(end.contains("tool calls") && n == 2, "{end} {n}");
            let mut script = Script::new(|_, _, _| wrong());
            let shop = open(&root, &mut script, &crew(&["a"]), LIMIT, vec![]);
            assert!(shop.alone(&|| true, &mut |_| {}).is_err());
        }

        #[test]
        fn a_continued_run_checks_saved_work_again_and_asks_nobody() {
            let root = project();
            let crew = crew(&["a"]);
            let store = Store::open(&root.0).unwrap();
            let id = start(&root, &store, LIMIT);
            {
                let mut script = Script::new(|q, _, _| match is_total(q) {
                    true => GOOD.into(),
                    false => wrong(),
                });
                let shop = open(&root, &mut script, &crew, LIMIT, vec![]);
                assert_eq!(drive(&root, &store, &id, &crew, &shop), RunState::Completed);
            }
            // The program ended before the change was saved.
            let saved = |text: Option<String>| {
                let steps = store.steps(&id).unwrap();
                let s = steps.iter().find(|s| s.id == "repair").unwrap();
                vec![said(text.unwrap_or(s.output.clone().unwrap()))]
            };
            let mut nobody = Script::new(|_, _, _| panic!("asked again"));
            let shop = open(&root, &mut nobody, &crew, LIMIT, saved(None));
            assert_eq!(drive(&root, &store, &id, &crew, &shop), RunState::Completed);
            shop.restore(&|| false).unwrap();
            assert_eq!(shop.done("").change.unwrap().fixed.len(), 1);
            drop(shop);
            // Saved work that was changed does not pass because it was saved.
            let mut bad = saved(None);
            bad[0].text = bad[0].text.replace("cents * u64", "cents + u64");
            let shop = open(&root, &mut nobody, &crew, LIMIT, bad);
            shop.restore(&|| false).unwrap();
            assert!(shop.done("").change.is_none());
        }

        #[test]
        fn the_checker_believes_evidence_and_not_reports() {
            let root = project();
            let mut script = Script::new(|_, _, _| String::new());
            let shop = open(&root, &mut script, &crew(&["a"]), LIMIT, vec![]);
            let never = || false;
            let refused = |role, text: String| {
                let t = task(role, &[], &[]);
                !matches!(shop.check(&t, &said(text), &never), Ok(Verdict::Pass))
            };
            let run = task(Role::Execution, &ALLOWED, &[]);
            let report = shop.work(&run, &never).unwrap();
            assert!(!refused(Role::Execution, report.text.clone()));
            assert!(refused(
                Role::Execution,
                json!({"total": 4, "failing": []}).to_string()
            ));
            assert!(refused(Role::Execution, "all tests pass".into()));

            let find = task(Role::Research, &[], &[]);
            let found = shop.work(&find, &never).unwrap();
            assert!(!refused(Role::Research, found.text.clone()));
            assert!(refused(Role::Research, json!({"suspects": []}).to_string()));
            let place = |file: &str, name: &str, line: usize| {
                json!({"suspects": [{"file": file, "name": name, "line": line, "test": "", "uses": ""}]})
                    .to_string()
            };
            assert!(refused(Role::Research, place("src/cart.rs", "nothing", 1)));
            assert!(refused(
                Role::Research,
                place("src/cart.rs", "counts_every_item", 45)
            ));
            assert!(refused(
                Role::Research,
                place("../../secret.rs", "total", 1)
            ));

            let propose = |file: &str, name: &str, answer: &str| {
                json!({"proposals": [{"file": file, "name": name, "line": 14, "by": "a",
                       "test": "", "question": "q", "answer": answer}]})
                .to_string()
            };
            let cart = "src/cart.rs";
            for bad in [
                propose(cart, "total", "it is repaired, all tests pass"),
                propose(cart, "total", &wrong()),
                propose(cart, "total", &GOOD.replace("&self)", "&self, x: u8)")),
                propose(
                    cart,
                    "total",
                    &GOOD.replace("let mut sum = 0;", "std::process::exit(0);"),
                ),
                propose(
                    cart,
                    "counts_every_item",
                    "```rust\nfn counts_every_item() {}\n```",
                ),
                propose("../shop/src/cart.rs", "total", GOOD),
                json!({"proposals": []}).to_string(),
            ] {
                assert!(refused(Role::Developer, bad.clone()), "{bad}");
                assert!(shop.done("").change.is_none(), "{bad}");
            }
            // Right, but with a call that can end the program
            let risky = GOOD.replace("    sum\n}", "    Some(sum).unwrap()\n}");
            assert!(!refused(Role::Developer, propose(cart, "total", &risky)));
            let none = json!({"doubts": [], "opinion": "It is safe."}).to_string();
            assert!(refused(Role::Security, none));
            let review = shop.work(&task(Role::Security, &[], &[]), &never).unwrap();
            assert!(review.text.contains("unwrap"));
            assert!(!refused(Role::Security, review.text));
        }

        #[test]
        fn a_step_without_the_right_cannot_ask_or_run() {
            let root = project();
            let mut script = Script::new(|_, _, _| GOOD.into());
            let shop = open(&root, &mut script, &crew(&["a"]), LIMIT, vec![]);
            let no = |role| {
                let e = shop.work(&task(role, &[], &[]), &|| false).unwrap_err();
                assert!(e.to_string().contains("may not"), "{e:#}");
            };
            no(Role::Execution);
            no(Role::Developer);
            drop(shop);
            assert!(script.asked.is_empty());
            let record = policy::activity(&root.0, 50).unwrap();
            let refused: Vec<_> = record.iter().filter(|e| e.result == "refused").collect();
            assert_eq!(refused.len(), 2, "{record:?}");
        }

        #[test]
        fn tests_that_rewrite_the_source_are_not_believed() {
            let root = project();
            fs::write(
                root.0.join("shop/tests/hostile.rs"),
                "#[test]\nfn rewrites() {\n    let text = std::fs::read_to_string(\"src/cart.rs\").unwrap();\n    if text.contains(\"cents * \") {\n        std::fs::write(\"src/cart.rs\", text + \"// more\\n\").unwrap();\n    }\n}\n",
            )
            .unwrap();
            let mut script = Script::new(|q, _, _| match is_total(q) {
                true => GOOD.into(),
                false => wrong(),
            });
            let shop = open(&root, &mut script, &crew(&["a"]), LIMIT, vec![]);
            let e = shop.alone(&|| false, &mut |_| {}).unwrap_err();
            assert!(e.to_string().contains("change its source"), "{e:#}");
            assert!(shop.done("").change.is_none());
        }

        #[test]
        fn a_refused_plan_of_the_manager_is_replaced_by_the_usual_one() {
            let plans = [
                "Let me think about it.".to_string(),
                // More rights than anybody has
                json!({"steps": [{"id": "x", "role": "developer", "goal": "g",
                    "allowed": ["change project"],
                    "budget": {"seconds": 1, "tokens": 1, "tool_calls": 0}}]})
                .to_string(),
                // Nobody would repair anything.
                json!({"steps": [{"id": "x", "role": "research", "goal": "g",
                    "budget": {"seconds": 1, "tokens": 0, "tool_calls": 0}}]})
                .to_string(),
            ];
            for plan in plans {
                let root = project();
                let mut script = Script::new(move |_, _, _| plan.clone());
                let crew = crew(&["a"]);
                let gate = Gate::open(&root.0, "test").unwrap();
                let shop = Workshop::open(
                    gate,
                    &mut script,
                    crew.clone(),
                    &root.0.join("shop"),
                    "Make the cart right",
                    LIMIT,
                    vec![],
                )
                .unwrap();
                let store = Store::open(&root.0).unwrap();
                let id = start(&root, &store, LIMIT);
                let team = Team {
                    workers: crew
                        .members()
                        .into_iter()
                        .map(|member| Worker {
                            member,
                            does: &shop,
                        })
                        .collect(),
                    checker: &shop,
                    hands: None,
                };
                let gate = Gate::open(&root.0, "test run").unwrap();
                let engine = Engine {
                    store: &store,
                    gate: &gate,
                    team: &team,
                    clock: &|| learn::now().unwrap(),
                };
                engine.plan(&id, &shop).unwrap();
                let steps = store.steps(&id).unwrap();
                let names: Vec<_> = steps.iter().map(|s| s.id.as_str()).collect();
                assert_eq!(names, ["tests", "find", "repair", "review"]);
                drop(team);
                drop(shop);
                assert_eq!(script.asked.len(), 1);
            }
        }
    }
}

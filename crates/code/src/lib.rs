//! The Developer worker: repairs a failing test in a private copy of a Rust
//! project and proposes the change. It never edits the project itself.

pub mod change;
pub mod project;
pub mod source;

use anyhow::{Result, ensure};
use change::{Change, FileEdit, Repair, State};
use policy::{Action, Gate};
use project::{Copy, TestRun};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::Path,
    time::{Duration, Instant},
};

pub struct Limits<'a> {
    /// Asked often; `true` ends the work
    pub stop: &'a dyn Fn() -> bool,
    pub time: Duration,
    pub answers: usize,
    /// Also show what the test printed and the code the function relies on
    pub more_context: bool,
}

const TEST_LIMIT: Duration = Duration::from_secs(300);

pub enum Outcome {
    Proposed(Box<Change>),
    /// Nothing fails, so there is nothing to repair
    NothingFails,
    /// Why no fix was found, and what was tried
    GaveUp(String, Vec<Value>),
}

/// `ask` gets a question and an attempt number and returns the model's reply.
/// `say` receives progress for the user.
#[allow(clippy::too_many_arguments)]
pub fn repair(
    gate: &Gate,
    workspace: &Path,
    goal: &str,
    worker: &str,
    limits: &Limits<'_>,
    mut ask: impl FnMut(&str, usize) -> Result<String>,
    mut say: impl FnMut(&str),
) -> Result<Outcome> {
    let end = Instant::now() + limits.time;
    let copy = gate.act(
        Action::CopyProject,
        &workspace.display().to_string(),
        || Copy::new(workspace),
    )?;
    if !copy.skipped.is_empty() {
        say(&format!(
            "not copied (links or possible secrets): {}",
            copy.skipped.join(", ")
        ));
    }
    say("running the project's tests in a closed copy");
    let mut before = gate.act(Action::RunTests, "before any change", || {
        copy.test(TEST_LIMIT.min(limits.time), limits.stop)
    })?;
    ensure!(!(limits.stop)(), "stopped");
    ensure!(
        before.finished,
        "the project's tests could not run in the closed copy. If a library is missing, run `cargo fetch` in the project first.\n{}",
        tail(&before.log)
    );
    let failing: Vec<String> = before.failing().into_iter().map(str::to_string).collect();
    let mut steps = vec![json!({"step": "tests", "total": before.tests.len(), "failing": failing})];
    if failing.is_empty() {
        return Ok(Outcome::NothingFails);
    }
    let (mut answers, mut tried) = (0, BTreeSet::new());
    let (mut edits, mut repairs) = (Vec::<FileEdit>::new(), Vec::<Repair>::new());
    // Each round repairs one function; the next one continues from there.
    let why = 'rounds: loop {
        let left: Vec<String> = before.failing().into_iter().map(str::to_string).collect();
        if left.is_empty() {
            break "every test passes".to_string();
        }
        let (mut all, mut files) = (Vec::new(), Vec::new());
        for f in copy.rust_files()? {
            let text = copy.read(&f)?;
            all.extend(source::functions(&f, &text));
            files.push((f, text));
        }
        // First the most likely answer for every suspect, then other attempts.
        for attempt in 0..3 {
            for test in &left {
                let name = test.rsplit(' ').next().unwrap_or(test);
                let own = name.rsplit("::").next().unwrap_or(name);
                let Some(t) = all.iter().find(|f| f.is_test && f.name == own) else {
                    continue;
                };
                let test_code = source::text_of(t, &copy.read(&t.file)?);
                for f in source::suspects(&all, name, goal).into_iter().take(5) {
                    let file = copy.read(&f.file)?;
                    let code = source::text_of(f, &file);
                    let question = if limits.more_context {
                        let printed = before.messages.get(test).map_or("", String::as_str);
                        let related = source::related(f, &all, &files, 3000);
                        eval::question_with_context(&code, &test_code, printed, &related)
                    } else {
                        eval::question(&code, &test_code)
                    };
                    if !tried.insert((attempt, question.clone())) {
                        continue;
                    }
                    if (limits.stop)() {
                        break 'rounds "it was stopped".into();
                    }
                    if answers == limits.answers {
                        break 'rounds format!("tried {answers} answers, the most allowed");
                    }
                    if Instant::now() > end {
                        break 'rounds "the time limit was reached".into();
                    }
                    answers += 1;
                    say(&format!("trying to repair `{}` in {}", f.name, f.file));
                    let about = format!("`{}` in {}", f.name, f.file);
                    let reply = gate.act(Action::AskModel, &about, || ask(&question, attempt))?;
                    let mut step =
                        json!({"step": "answer", "function": f.name, "file": f.file, "test": test});
                    let new = eval::extract_code(&reply)
                        .ok_or_else(|| anyhow::anyhow!("the answer has no code"))
                        .and_then(|code| source::replace(f, &file, code));
                    let result = match new {
                        Err(e) => format!("{e:#}"),
                        Ok(text) => {
                            copy.write(&f.file, &text)?;
                            let left = end.saturating_duration_since(Instant::now());
                            let after =
                                gate.act(Action::RunTests, &format!("new {about}"), || {
                                    copy.test(TEST_LIMIT.min(left), limits.stop)
                                })?;
                            if after.improves(&before) {
                                say("  yes: the tests improved");
                                step["result"] = json!("tests improved");
                                steps.push(step);
                                match edits.iter_mut().find(|e| e.file == f.file) {
                                    Some(e) => e.after = text,
                                    None => edits.push(FileEdit {
                                        file: f.file.clone(),
                                        before: file,
                                        after: text,
                                    }),
                                }
                                let same = |r: &&Repair| r.file == f.file && r.function == f.name;
                                if repairs.iter().find(same).is_none() {
                                    repairs.push(Repair {
                                        file: f.file.clone(),
                                        function: f.name.clone(),
                                        question,
                                    });
                                }
                                before = after;
                                continue 'rounds;
                            }
                            copy.write(&f.file, &file)?;
                            if after.finished {
                                "the tests did not improve".into()
                            } else {
                                "it does not build or finish".into()
                            }
                        }
                    };
                    say(&format!("  no: {result}"));
                    step["result"] = json!(result);
                    steps.push(step);
                }
            }
        }
        break if answers == 0 {
            "found no function in `src` that the failing tests use".into()
        } else {
            "no answer made the tests pass".into()
        };
    };
    if repairs.is_empty() {
        return Ok(Outcome::GaveUp(why, steps));
    }
    steps.push(json!({"step": "end", "why": why}));
    Ok(Outcome::Proposed(Box::new(Change {
        id: 0,
        workspace: workspace.to_path_buf(),
        goal: goal.into(),
        worker: worker.into(),
        files: edits,
        repairs,
        fixed: fixed(&failing, &before),
        remaining: before.failing().into_iter().map(str::to_string).collect(),
        steps,
        state: State::Proposed,
    })))
}

fn fixed(failing: &[String], after: &TestRun) -> Vec<String> {
    let still = after.failing();
    failing
        .iter()
        .filter(|t| !still.contains(t.as_str()))
        .cloned()
        .collect()
}

fn tail(log: &str) -> String {
    let lines: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(15)..].join("\n")
}

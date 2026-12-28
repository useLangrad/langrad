//! Scores a model on bug-fixing tasks.

use anyhow::Result;
use engine::{Chat, SamplerConfig};
use eval::{Outcome, Runner, Task, extract_code, skills::Question};
use serde_json::{Value, json};
use std::{ops::ControlFlow, path::Path};

const GREEDY: SamplerConfig = SamplerConfig {
    temperature: 0.0,
    top_p: 1.0,
    top_k: 1,
    seed: 0,
};

/// Continue an exam from the first unanswered task. Stops early, keeping the
/// answers so far, as soon as `pause` gives a reason.
pub fn sit(
    chat: &mut Chat,
    tasks: &[Task],
    results: &mut Vec<Value>,
    mut pause: impl FnMut() -> Option<String>,
) -> Result<Option<String>> {
    let runner = Runner::new()?;
    for t in &tasks[results.len()..] {
        if let Some(reason) = pause() {
            return Ok(Some(reason));
        }
        let a = chat.ask(&t.prompt(), 400, GREEDY, |_| ControlFlow::Continue(()))?;
        let code = extract_code(&a.text);
        let outcome = match code {
            None => Outcome::NoCode,
            Some(c) => runner.score(c, &t.tests)?,
        };
        // Tells "tried and got it wrong" apart from "changed nothing".
        let squash = |s: &str| s.split_whitespace().collect::<String>();
        let unchanged = code.is_some_and(|c| squash(c) == squash(&t.buggy));
        eprintln!(
            "{:<16} {outcome:?}{}",
            t.name,
            if unchanged { " (unchanged)" } else { "" }
        );
        results
            .push(json!({"task": t.name, "outcome": outcome, "unchanged": unchanged, "answer": a}));
    }
    Ok(None)
}

/// Ask the general questions, continuing like `sit`.
pub fn general(
    chat: &mut Chat,
    questions: &[Question],
    results: &mut Vec<bool>,
    mut pause: impl FnMut() -> Option<String>,
) -> Result<Option<String>> {
    for q in &questions[results.len()..] {
        if let Some(reason) = pause() {
            return Ok(Some(reason));
        }
        let a = chat.ask(&q.question, 60, GREEDY, |_| ControlFlow::Continue(()))?;
        results.push(q.correct(&a.text));
    }
    Ok(None)
}

pub fn passed(result: &Value) -> bool {
    result["outcome"] == json!(Outcome::Passed)
}

pub fn evaluate(
    chat: &mut Chat,
    suite: &Path,
    mut report: Value,
    out: Option<&Path>,
    as_json: bool,
) -> Result<()> {
    let tasks = eval::load_suite(suite)?;
    let mut results = Vec::new();
    sit(chat, &tasks, &mut results, || None)?;
    let fixed = results.iter().filter(|r| passed(r)).count();
    report["device"] = json!(chat.device());
    report["decoding"] = json!("greedy");
    report["passed"] = json!(fixed);
    report["total"] = json!(tasks.len());
    report["results"] = json!(results);
    if let Some(p) = out {
        std::fs::write(p, serde_json::to_vec_pretty(&report)?)?;
    }
    if as_json {
        println!("{report}");
    } else {
        println!("{fixed}/{} fixed", tasks.len());
    }
    Ok(())
}

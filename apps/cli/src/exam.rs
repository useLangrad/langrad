//! Scores a model on bug-fixing tasks.

use anyhow::Result;
use engine::{Chat, SamplerConfig};
use eval::{Outcome, Runner, Task, extract_code, skills::Question};
use serde_json::{Value, json};
use std::{ops::ControlFlow, path::Path};

pub const GREEDY: SamplerConfig = SamplerConfig {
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
    answers: usize,
    mut pause: impl FnMut() -> Option<String>,
) -> Result<Option<String>> {
    let runner = Runner::new()?;
    for t in &tasks[results.len()..] {
        if let Some(reason) = pause() {
            return Ok(Some(reason));
        }
        // First the most likely answer; others only while none was right.
        let mut tries = 0;
        let (a, outcome) = loop {
            let sampling = if tries == 0 {
                GREEDY
            } else {
                SamplerConfig {
                    temperature: 0.7,
                    top_p: 0.8,
                    top_k: 20,
                    seed: tries as u64,
                }
            };
            let a = chat.ask(&t.prompt(), 400, sampling, |_| ControlFlow::Continue(()))?;
            let outcome = match extract_code(&a.text) {
                None => Outcome::NoCode,
                Some(c) => runner.score(c, &t.tests)?,
            };
            tries += 1;
            if tries >= answers || outcome == Outcome::Passed {
                break (a, outcome);
            }
        };
        let code = extract_code(&a.text);
        // Tells "tried and got it wrong" apart from "changed nothing".
        let squash = |s: &str| s.split_whitespace().collect::<String>();
        let unchanged = code.is_some_and(|c| squash(c) == squash(&t.buggy));
        eprintln!(
            "{:<16} {outcome:?}{}",
            t.name,
            if unchanged { " (unchanged)" } else { "" }
        );
        results
            .push(json!({"task": t.name, "outcome": outcome, "unchanged": unchanged, "tries": tries, "answer": a}));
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
    answers: usize,
    mut report: Value,
    out: Option<&Path>,
    as_json: bool,
) -> Result<()> {
    let tasks = eval::load_suite(suite)?;
    let mut results = Vec::new();
    sit(chat, &tasks, &mut results, answers, || None)?;
    let fixed = results.iter().filter(|r| passed(r)).count();
    report["device"] = json!(chat.device());
    report["decoding"] = json!("greedy");
    report["answers_allowed"] = json!(answers);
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

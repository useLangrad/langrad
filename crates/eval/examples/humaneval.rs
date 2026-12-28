//! Scores answers to the HumanEval problems for Rust (MultiPL-E).
//!
//! usage: humaneval PROBLEMS.jsonl ANSWERS.jsonl > RESULTS.jsonl

use anyhow::{Context, Result, ensure};
use eval::{Outcome, Runner, extract_code};
use serde_json::{Value, json};
use std::fs;

fn rows(path: &str) -> Result<Vec<Value>> {
    let text = fs::read_to_string(path).with_context(|| path.to_string())?;
    Ok(text
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    ensure!(args.len() == 2, "usage: humaneval PROBLEMS ANSWERS");
    let (problems, answers) = (rows(&args[0])?, rows(&args[1])?);
    ensure!(problems.len() == answers.len(), "an answer is missing");
    let runner = Runner::new()?;
    let mut passed = 0;
    for (p, a) in problems.iter().zip(&answers) {
        let text = |v: &Value, k: &str| -> Result<String> {
            Ok(v[k].as_str().with_context(|| format!("no {k}"))?.into())
        };
        let (name, answer) = (text(p, "name")?, text(a, "answer")?);
        ensure!(name == text(a, "id")?, "answers are in another order");
        // The checks close the function first and then stand in `main`.
        let checks = text(p, "tests")?;
        let checks = checks
            .strip_prefix("}\n\nfn main() {")
            .context("unexpected checks")?;
        let code = extract_code(&answer).unwrap_or(&answer);
        let solution = format!("{code}\npub fn langrad_checks() {{{checks}");
        let test = "#[test]\nfn check() { langrad_checks() }\n";
        let outcome = runner.score(&solution, test)?;
        passed += usize::from(matches!(outcome, Outcome::Passed));
        println!("{}", json!({"name": name, "outcome": outcome}));
    }
    eprintln!("{passed} of {} solved", problems.len());
    Ok(())
}

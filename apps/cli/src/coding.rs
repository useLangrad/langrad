//! `run` lets a worker repair a project; `changes` reviews what it proposes.

use crate::{corrections, open_chat, workers};
use anyhow::{Result, ensure};
use clap::{Args, Subcommand};
use code::{
    Limits, Outcome,
    change::{Change, Changes, State, word},
    project::plain,
};
use engine::{Chat, Device, SamplerConfig, store::Store};
use learn::{Corrections, New};
use serde_json::json;
use std::{
    io::{IsTerminal, Write},
    ops::ControlFlow,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Args)]
pub struct RunArgs {
    worker: String,
    /// The Rust project to repair. It is copied; nothing in it is changed.
    #[arg(long)]
    workspace: PathBuf,
    /// What to do; functions you name are tried first
    #[arg(long, default_value = "Fix the failing tests")]
    goal: String,
    /// Stop after this many minutes
    #[arg(long, default_value_t = 10)]
    minutes: u64,
    /// Stop after this many answers from the model
    #[arg(long, default_value_t = 8)]
    answers: usize,
    /// Also show the model what the test printed and the types and functions
    /// involved. Not yet proven to help.
    #[arg(long)]
    more_context: bool,
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    device: Device,
}

#[derive(Subcommand)]
pub enum Command {
    /// List proposed and used changes
    List,
    /// Show one change
    Show { id: u32 },
    /// Write a change into the project, after you approve it
    Apply {
        id: u32,
        /// Approve without a question, using the code from `changes show`
        #[arg(long)]
        approve: Option<String>,
    },
    /// Refuse a change
    Reject { id: u32 },
    /// Learn from the version you wrote yourself after a change
    Learn {
        id: u32,
        /// Also let it be used for training on this computer
        #[arg(long)]
        allow_training: bool,
    },
    /// Put the project back as it was before a change
    Undo { id: u32 },
}

/// First the most likely answer, then others.
pub fn ask_for_fix(
    chat: &mut Chat,
    question: &str,
    attempt: usize,
    stop: &dyn Fn() -> bool,
) -> Result<String> {
    let sampling = SamplerConfig {
        temperature: if attempt == 0 { 0.0 } else { 0.7 },
        top_p: 0.8,
        top_k: 20,
        seed: attempt as u64,
    };
    let answer = chat.ask(question, 800, sampling, |_| {
        if stop() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })?;
    Ok(answer.text)
}

pub fn run(home: &Path, store: &Store, args: &RunArgs, as_json: bool) -> Result<()> {
    let active = workers::active(home, &args.worker)?;
    let limits = Limits {
        stop: &|| false,
        time: Duration::from_secs(args.minutes * 60),
        answers: args.answers,
        more_context: args.more_context,
    };
    let end = Instant::now() + limits.time;
    let mut chat = None;
    let about = format!("{}: {}", args.worker, args.goal);
    let outcome = code::repair(
        &policy::Gate::open(home, &about)?,
        &args.workspace.canonicalize()?,
        &args.goal,
        &format!("{} ({})", args.worker, workers::number_name(active.number)),
        &limits,
        |question, attempt| {
            // The model is loaded only when there is something to repair.
            if chat.is_none() {
                chat = Some(open_chat(
                    store,
                    &active.model,
                    args.device,
                    4096,
                    active.adapter.as_deref(),
                )?);
            }
            let chat = chat.as_mut().expect("just loaded");
            ask_for_fix(chat, question, attempt, &|| Instant::now() > end)
        },
        |line| eprintln!("{}", plain(line)),
    )?;
    match outcome {
        Outcome::Proposed(change) => {
            let change = Changes::open(home)?.propose(*change)?;
            show(&change, as_json)
        }
        Outcome::NothingFails => {
            if as_json {
                println!("{}", json!({"result": "nothing_fails"}));
            } else {
                println!("all tests already pass; there is nothing to repair");
            }
            Ok(())
        }
        Outcome::GaveUp(why, steps) => {
            if as_json {
                println!(
                    "{}",
                    json!({"result": "gave_up", "why": why, "steps": steps})
                );
            }
            anyhow::bail!("no repair found: {why}. The project was not changed")
        }
    }
}

pub fn changes(home: &Path, command: Command, as_json: bool) -> Result<()> {
    let changes = Changes::open(home)?;
    let done = match command {
        Command::List => {
            let all = changes.list()?;
            if as_json {
                println!("{}", serde_json::to_string(&all)?);
            } else if all.is_empty() {
                println!("no changes yet");
            } else {
                for c in all {
                    println!(
                        "{}\t{}\t{} in {}\t{}",
                        c.id,
                        word(c.state),
                        c.function_names(),
                        c.file_names(),
                        plain(&c.workspace.display().to_string())
                    );
                }
            }
            return Ok(());
        }
        Command::Show { id } => return show(&changes.get(id)?, as_json),
        Command::Apply { id, approve } => {
            let approval = match approve {
                Some(code) => code,
                None => {
                    ensure!(
                        !as_json && std::io::stdin().is_terminal(),
                        "approval needed: look at `langrad changes show {id}`, then use --approve with its code"
                    );
                    let change = changes.get(id)?;
                    show(&change, false)?;
                    print!(
                        "\nWrite this change into {}? Type yes: ",
                        plain(&change.workspace.display().to_string())
                    );
                    std::io::stdout().flush()?;
                    let mut reply = String::new();
                    std::io::stdin().read_line(&mut reply)?;
                    ensure!(reply.trim() == "yes", "not approved; nothing was changed");
                    change.approval()
                }
            };
            changes.apply(id, &approval)?
        }
        Command::Learn { id, allow_training } => {
            return learn(home, &changes.get(id)?, allow_training, as_json);
        }
        Command::Reject { id } => changes.reject(id)?,
        Command::Undo { id } => changes.undo(id)?,
    };
    if as_json {
        println!("{}", json!({"change": done.id, "state": done.state}));
    } else {
        println!("change {} is {}", done.id, word(done.state));
        if done.state == State::Applied {
            println!("to go back: langrad changes undo {}", done.id);
        }
    }
    Ok(())
}

pub fn activity(home: &Path, last: u32, erase: bool, as_json: bool) -> Result<()> {
    if erase {
        policy::erase(home)?;
    }
    let all = policy::activity(home, last)?;
    if as_json {
        println!("{}", serde_json::to_string(&all)?);
    } else if all.is_empty() {
        println!("nothing recorded");
    }
    let (mut job, now) = (0, learn::now()?);
    for e in all.iter().filter(|_| !as_json) {
        if e.job != job {
            println!("{}. {} ({})", e.job, plain(&e.about), ago(now - e.time));
            job = e.job;
        }
        println!("   {:<8} {:<15} {}", e.result, e.action, plain(&e.detail));
    }
    Ok(())
}

fn ago(seconds: i64) -> String {
    let (n, unit) = match seconds {
        ..60 => return "just now".into(),
        60..3600 => (seconds / 60, "minute"),
        3600..86400 => (seconds / 3600, "hour"),
        _ => (seconds / 86400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// Runs the first test that showed the problem. People may copy this into a
/// terminal, and the project chose the name, so only plain names are used.
fn test_command(fixed: &[String]) -> String {
    let name = fixed.first().and_then(|t| t.rsplit(' ').next());
    let safe = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
    name.filter(|n| n.chars().all(safe))
        .map_or_else(String::new, |n| format!("cargo test -- --exact {n}"))
}

/// Save the user's own versions as corrections. Returns their numbers and how
/// many secrets were removed; none if the worker's versions were kept.
pub fn learn_from(home: &Path, c: &Change, allow_training: bool) -> Result<(Vec<i64>, usize)> {
    let block = |code: &str| format!("```rust\n{code}```");
    let (mut ids, mut removed) = (Vec::new(), 0);
    let db = Corrections::open(home)?;
    for l in c.lessons()? {
        let (id, secrets) = db.add(&New {
            model: c.worker.clone(),
            prompt: l.question,
            wrong: block(&l.wrong),
            right: block(&l.right),
            why: format!("own fix of `{}` in {}", l.function, l.file),
            family: "bug fixes".into(),
            language: "rust".into(),
            source: format!("{} before change {}, SHA-256 {}", l.file, c.id, l.source),
            command: test_command(&c.fixed),
        })?;
        if allow_training {
            db.approve(id, true)?;
        }
        ids.push(id);
        removed += secrets;
    }
    Ok((ids, removed))
}

fn learn(home: &Path, c: &Change, allow_training: bool, as_json: bool) -> Result<()> {
    let (ids, removed) = learn_from(home, c, allow_training)?;
    if as_json {
        println!(
            "{}",
            json!({"corrections": ids, "may_train": allow_training})
        );
    } else if ids.is_empty() {
        println!("you kept the worker's version, so there is nothing to correct");
    }
    for id in ids.iter().filter(|_| !as_json) {
        if allow_training {
            println!("saved correction {id}; the worker may learn from it on this computer");
        } else {
            corrections::saved(*id, removed);
        }
    }
    Ok(())
}

fn show(c: &Change, as_json: bool) -> Result<()> {
    if as_json {
        let mut v = serde_json::to_value(c)?;
        v["approval"] = json!(c.approval());
        v["diff"] = json!(c.diff());
        v["doubts"] = json!(c.doubts());
        println!("{v}");
        return Ok(());
    }
    println!("change {} ({}), by {}", c.id, word(c.state), c.worker);
    println!("project  {}", plain(&c.workspace.display().to_string()));
    println!("goal     {}\n", plain(&c.goal));
    print!("{}", c.diff());
    println!("\nnow pass: {}", plain(&c.fixed.join(", ")));
    if !c.remaining.is_empty() {
        println!("still fail: {}", plain(&c.remaining.join(", ")));
    }
    for d in c.doubts() {
        println!("look at this: {}", plain(&d));
    }
    if c.state == State::Proposed {
        println!("\nThe project has not been changed.");
        println!("  use it      langrad changes apply {}", c.id);
        println!("  refuse it   langrad changes reject {}", c.id);
        println!("  approval code {}", c.approval());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_hold_only_plain_test_names() {
        let command = |name: &str| test_command(&[format!("unittests src/lib.rs {name}")]);
        assert_eq!(command("tests::a_1"), "cargo test -- --exact tests::a_1");
        assert_eq!(command("a;touch${IFS}x"), "");
        assert_eq!(command("$(id)"), "");
    }
}

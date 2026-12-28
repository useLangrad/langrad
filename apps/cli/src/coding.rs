//! `run` lets a worker repair a project; `changes` reviews what it proposes.

use crate::{open_chat, workers};
use anyhow::{Result, ensure};
use clap::{Args, Subcommand};
use code::{
    Limits, Outcome,
    change::{Change, Changes, State, word},
};
use engine::{Device, SamplerConfig, store::Store};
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
    /// Put the project back as it was before a change
    Undo { id: u32 },
}

pub fn run(home: &Path, store: &Store, args: &RunArgs, as_json: bool) -> Result<()> {
    let active = workers::active(home, &args.worker)?;
    let limits = Limits {
        time: Duration::from_secs(args.minutes * 60),
        answers: args.answers,
    };
    let end = Instant::now() + limits.time;
    let mut chat = None;
    let outcome = code::repair(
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
            let sampling = SamplerConfig {
                temperature: if attempt == 0 { 0.0 } else { 0.7 },
                top_p: 0.8,
                top_k: 20,
                seed: attempt as u64,
            };
            let answer =
                chat.as_mut()
                    .expect("just loaded")
                    .ask(question, 800, sampling, |_| {
                        if Instant::now() > end {
                            ControlFlow::Break(())
                        } else {
                            ControlFlow::Continue(())
                        }
                    })?;
            Ok(answer.text)
        },
        |line| eprintln!("{line}"),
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
                        c.function,
                        c.file,
                        c.workspace.display()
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
                        change.workspace.display()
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

fn show(c: &Change, as_json: bool) -> Result<()> {
    if as_json {
        let mut v = serde_json::to_value(c)?;
        v["approval"] = json!(c.approval());
        v["diff"] = json!(c.diff());
        println!("{v}");
        return Ok(());
    }
    println!("change {} ({}), by {}", c.id, word(c.state), c.worker);
    println!("project  {}", c.workspace.display());
    println!("goal     {}\n", c.goal);
    print!("{}", c.diff());
    println!("\nnow pass: {}", c.fixed.join(", "));
    if !c.remaining.is_empty() {
        println!("still fail: {}", c.remaining.join(", "));
    }
    if c.state == State::Proposed {
        println!("\nThe project has not been changed.");
        println!("  use it      langrad changes apply {}", c.id);
        println!("  refuse it   langrad changes reject {}", c.id);
        println!("  approval code {}", c.approval());
    }
    Ok(())
}

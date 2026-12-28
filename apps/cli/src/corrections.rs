//! Commands for saving and reviewing corrections.

use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use code::project::plain;
use learn::{Correction, Corrections, New, remove_secrets};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Args)]
pub struct CorrectArgs {
    /// What the answer should have been
    #[arg(
        long,
        required_unless_present = "answer_file",
        conflicts_with = "answer_file"
    )]
    answer: Option<String>,
    /// Read the right answer from a file
    #[arg(long)]
    answer_file: Option<PathBuf>,
    /// What was wrong, in your own words
    #[arg(long, default_value = "")]
    why: String,
    /// Kind of task, such as "parser bugs"
    #[arg(long, default_value = "")]
    family: String,
    /// Programming language or spoken language
    #[arg(long, default_value = "")]
    language: String,
}

#[derive(Subcommand)]
pub enum Command {
    List,
    /// Show one correction in full, or the newest one
    Review {
        id: Option<i64>,
        #[arg(long)]
        last: bool,
    },
    /// Say a correction is right. Training needs its own permission.
    Approve {
        id: i64,
        /// Also let this correction be used for training. Leave out to take
        /// that permission back.
        #[arg(long)]
        allow_training: bool,
    },
    Reject {
        id: i64,
    },
    /// Replace the right answer from a file; it then needs a new review
    Edit {
        id: i64,
        #[arg(long)]
        answer_file: PathBuf,
    },
    /// Write all corrections to a new file, one JSON object per line
    Export {
        out: PathBuf,
    },
    /// Erase a correction for good
    Forget {
        id: i64,
    },
}

pub fn private_file(path: &Path, replace: bool) -> Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true);
    if replace {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .with_context(|| format!("writing {}", path.display()))
}

/// Keep the latest question and answer, and only that one, so it can be
/// corrected.
pub fn remember(home: &Path, model: &str, prompt: &str, answer: &str) -> Result<()> {
    let last = json!({"model": model, "prompt": remove_secrets(prompt).0,
                      "answer": remove_secrets(answer).0});
    fs::create_dir_all(home)?;
    private_file(&home.join("last.json"), true)?.write_all(last.to_string().as_bytes())?;
    Ok(())
}

pub fn correct(home: &Path, a: &CorrectArgs, as_json: bool) -> Result<()> {
    let last = fs::read_to_string(home.join("last.json")).map_err(|_| {
        anyhow::anyhow!("there is no answer to correct yet; use `langrad ask` first")
    })?;
    let last: Value = serde_json::from_str(&last)?;
    let field = |name: &str| last[name].as_str().unwrap_or_default().to_string();
    let right = match (&a.answer, &a.answer_file) {
        (Some(text), _) => text.clone(),
        (_, Some(p)) => {
            fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?
        }
        _ => unreachable!("clap requires one"),
    };
    let (id, removed) = Corrections::open(home)?.add(&New {
        model: field("model"),
        prompt: field("prompt"),
        wrong: field("answer"),
        right,
        why: a.why.clone(),
        family: a.family.clone(),
        language: a.language.clone(),
        ..New::default()
    })?;
    if as_json {
        println!("{}", json!({"id": id, "secrets_removed": removed}));
        return Ok(());
    }
    saved(id, removed);
    Ok(())
}

pub fn saved(id: i64, removed: usize) {
    println!("saved correction {id} on this computer; it is not used for training yet");
    note_removed(removed);
    println!("review it with `langrad corrections review {id}`");
}

fn note_removed(n: usize) {
    if n > 0 {
        println!("{n} possible password or key removed before saving");
    }
}

fn state(c: &Correction) -> &str {
    if c.may_train {
        "approved, may train"
    } else {
        &c.status
    }
}

pub fn run(home: &Path, command: Command, as_json: bool) -> Result<()> {
    let db = Corrections::open(home)?;
    // Commands that change one correction end by reporting its new state.
    let changed = match command {
        Command::List => {
            let all = db.list()?;
            if as_json {
                println!("{}", serde_json::to_string(&all)?);
            } else if all.is_empty() {
                println!("no corrections saved yet");
            } else {
                for c in all {
                    let first = c.prompt.lines().next().unwrap_or_default();
                    let short: String = first.chars().take(60).collect();
                    println!("{}\t{}\t{}", c.id, state(&c), plain(&short));
                }
            }
            return Ok(());
        }
        Command::Review { id, last } => {
            ensure!(id.is_none() || !last, "give a number or --last, not both");
            let c = id.map_or_else(|| db.last(), |id| db.get(id))?;
            let runs = db.runs_using(c.id)?;
            if as_json {
                println!("{}", json!({"correction": c, "used_by": runs}));
                return Ok(());
            }
            println!("correction {} ({})\n", c.id, state(&c));
            println!("QUESTION\n{}\n", plain(&c.prompt));
            println!("WRONG ANSWER\n{}\n", plain(&c.wrong));
            println!("RIGHT ANSWER\n{}\n", plain(&c.right));
            if !c.why.is_empty() {
                println!("WHY\n{}\n", plain(&c.why));
            }
            if !c.source.is_empty() {
                println!("SEEN IN\n{}\n{}\n", plain(&c.source), plain(&c.command));
            }
            for r in runs {
                println!("used by {r}");
            }
            return Ok(());
        }
        Command::Export { out } => {
            let all = db.list()?;
            let mut file = private_file(&out, false)?;
            for c in &all {
                writeln!(file, "{}", serde_json::to_string(c)?)?;
            }
            if as_json {
                println!("{}", json!({"exported": all.len(), "file": out}));
            } else {
                println!("wrote {} corrections to {}", all.len(), out.display());
            }
            return Ok(());
        }
        Command::Forget { id } => {
            let runs = db.forget(id)?;
            if as_json {
                println!("{}", json!({"forgotten": id, "used_by": runs}));
                return Ok(());
            }
            println!("correction {id} erased");
            for r in &runs {
                println!("{r} was trained with it; train again to remove its influence");
            }
            return Ok(());
        }
        Command::Approve { id, allow_training } => {
            db.approve(id, allow_training)?;
            id
        }
        Command::Reject { id } => {
            db.reject(id)?;
            id
        }
        Command::Edit { id, answer_file } => {
            let text = fs::read_to_string(&answer_file)
                .with_context(|| format!("reading {}", answer_file.display()))?;
            let removed = db.edit(id, &text)?;
            if !as_json {
                note_removed(removed);
            }
            id
        }
    };
    let c = db.get(changed)?;
    if as_json {
        println!(
            "{}",
            json!({"id": c.id, "status": c.status, "may_train": c.may_train})
        );
    } else {
        println!("correction {} is now: {}", c.id, state(&c));
    }
    Ok(())
}

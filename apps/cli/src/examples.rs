//! A person's own examples from a file: questions with right answers for one
//! worker to learn from.

use crate::workers;
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use engine::{Config, Tokenizer, pairs::read, store::Store};
use learn::{Corrections, versions::Workers};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

const BIGGEST: u64 = 20_000_000;
/// Longer ones need more memory than small computers have.
const LONGEST: usize = 1024;

#[derive(Subcommand)]
pub enum Command {
    /// Give a worker a file of questions with right answers to learn from. It
    /// may be .jsonl, .json or .csv
    Add { worker: String, file: PathBuf },
    /// Which files the workers learn from
    List,
    /// Erase the examples of a file for good
    Forget { worker: String, file: String },
}

/// Save the examples in `text` for one worker, and say what was left out.
pub fn add(home: &Path, store: &Store, worker: &str, name: &str, text: &str) -> Result<Value> {
    ensure!(
        text.len() as u64 <= BIGGEST,
        "the file is larger than 20 MB"
    );
    ensure!(
        !name.is_empty() && name.len() <= 200 && !name.contains(char::is_control),
        "give the file a shorter name"
    );
    let active = workers::active(home, worker)?;
    let mut found = read(name, text)?;
    let dir = store.path(&active.model)?;
    let tokenizer = Tokenizer::load(&dir.join("tokenizer.json"))?;
    found.fit(&tokenizer, &Config::load(&dir)?, LONGEST)?;
    let done = Corrections::open(home)?.add_examples(worker, name, &found.pairs)?;
    let first: Vec<_> = found.pairs.iter().take(3).collect();
    Ok(json!({"worker": worker, "file": name, "saved": done, "left_out": found, "first": first}))
}

pub fn add_file(home: &Path, store: &Store, worker: &str, file: &Path) -> Result<Value> {
    let size = fs::metadata(file)
        .with_context(|| format!("reading {}", file.display()))?
        .len();
    ensure!(size <= BIGGEST, "the file is larger than 20 MB");
    let raw = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let text = String::from_utf8(raw).context("the file is not saved as UTF-8 text")?;
    let name = file.file_name().context("give a file")?.to_string_lossy();
    add(home, store, worker, &name, &text)
}

/// What `add` did, in words.
pub fn tell(r: &Value) {
    let n = |a: &str, b: &str| r[a][b].as_u64().unwrap_or(0);
    let worker = r["worker"].as_str().unwrap_or_default();
    println!(
        "{worker} may learn from {} new examples",
        n("saved", "added")
    );
    for (count, what) in [
        (
            n("saved", "aside"),
            "of them are kept out of training, to test it with",
        ),
        (n("saved", "known"), "were there already"),
        (
            n("left_out", "incomplete"),
            "left out: no question or no answer",
        ),
        (n("left_out", "too_long"), "left out: too long"),
        (
            n("left_out", "not_offered"),
            "left out: in a language that is not offered",
        ),
        (
            n("left_out", "shortened"),
            "longer conversations: only their first exchange is used",
        ),
        (
            n("saved", "secrets_removed"),
            "possible passwords or keys removed before saving",
        ),
    ] {
        if count > 0 {
            println!("  {count} {what}");
        }
    }
}

pub fn run(home: &Path, store: &Store, command: Command, as_json: bool) -> Result<()> {
    match command {
        Command::Add { worker, file } => {
            let r = add_file(home, store, &worker, &file)?;
            if as_json {
                println!("{r}");
            } else {
                tell(&r);
                println!("  langrad teach {worker}");
            }
        }
        Command::List => {
            let all = Corrections::open(home)?.files()?;
            if as_json {
                println!("{}", json!(all));
            } else if all.is_empty() {
                println!("no worker has a file of examples yet");
            }
            for f in all.iter().filter(|_| !as_json) {
                println!(
                    "{}\t{}\t{} examples, {} kept out of training",
                    f.worker, f.file, f.examples, f.aside
                );
            }
        }
        Command::Forget { worker, file } => {
            Workers::open(home)?.model(&worker)?;
            let (n, runs) = Corrections::open(home)?.forget_file(&worker, &file)?;
            if as_json {
                println!("{}", json!({"forgotten": n, "used_by": runs}));
            } else {
                println!("{n} examples erased");
                for r in runs {
                    println!("{r} was trained with them; teach again to remove their influence");
                }
            }
        }
    }
    Ok(())
}

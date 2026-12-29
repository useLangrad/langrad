//! Commands for workers and their trained versions.

use anyhow::{Context, Result};
use clap::Subcommand;
use engine::{Config, adapter::Adapter, gguf, quant::Format, store::Store};
use learn::versions::{Active, Workers};
use serde_json::json;
use std::path::{Path, PathBuf};

#[derive(Subcommand)]
pub enum Command {
    /// Make a new worker that starts from an installed model
    Create {
        name: String,
        #[arg(long, default_value = "qwen3-1.7b")]
        model: String,
    },
    /// Store a trained add-on as a new version, without using it yet
    Add {
        name: String,
        adapter: PathBuf,
        #[arg(long, default_value = "")]
        note: String,
    },
}

pub fn run(home: &Path, store: &Store, command: Command, as_json: bool) -> Result<()> {
    let mut workers = Workers::open(home)?;
    match command {
        Command::Create { name, model } => {
            store.path(&model)?;
            workers.create(&name, &model)?;
            if as_json {
                println!("{}", json!({"worker": name, "model": model}));
            } else {
                println!("created {name}, starting from {model}");
            }
        }
        Command::Add {
            name,
            adapter,
            note,
        } => {
            // Refuse a file that does not fit this worker's model.
            let model = store.path(&workers.model(&name)?)?;
            Adapter::load(&adapter, &Config::load(&model)?)?;
            let number = workers.add(&name, &adapter, &note)?;
            if as_json {
                println!("{}", json!({"worker": name, "version": number}));
            } else {
                println!("stored version {number}; use it with `langrad keep {name} {number}`");
            }
        }
    }
    Ok(())
}

pub fn number_name(n: i64) -> String {
    match n {
        0 => "the untrained model".into(),
        n => format!("version {n}"),
    }
}

/// The version in use, with a warning about any that had to be skipped.
pub fn active(home: &Path, worker: &str) -> Result<Active> {
    let a = Workers::open(home)?.active(worker)?;
    for n in &a.damaged {
        eprintln!(
            "version {n} of {worker} is missing or damaged; using {} instead",
            number_name(a.number)
        );
    }
    crate::market::may_run(home, worker, a.number)?;
    Ok(a)
}

pub fn versions(home: &Path, worker: &str, as_json: bool) -> Result<()> {
    let all = Workers::open(home)?.versions(worker)?;
    if as_json {
        println!("{}", serde_json::to_string(&all)?);
        return Ok(());
    }
    let mark = |on: bool| if on { "*" } else { " " };
    println!("{} 0\tuntrained model", mark(all.iter().all(|v| !v.active)));
    for v in all {
        println!(
            "{} {}\t{}\t{}{}",
            mark(v.active),
            v.number,
            &v.sha256[..12],
            v.note,
            if v.rejected { " (rejected)" } else { "" }
        );
    }
    Ok(())
}

pub fn keep(home: &Path, worker: &str, number: i64, as_json: bool) -> Result<()> {
    Workers::open(home)?.keep(worker, number)?;
    report(home, worker, as_json)
}

pub fn reject(home: &Path, worker: &str, number: i64, as_json: bool) -> Result<()> {
    Workers::open(home)?.reject(worker, number)?;
    report(home, worker, as_json)
}

pub fn undo(home: &Path, worker: &str, as_json: bool) -> Result<()> {
    Workers::open(home)?.undo(worker)?;
    report(home, worker, as_json)
}

fn report(home: &Path, worker: &str, as_json: bool) -> Result<()> {
    let a = active(home, worker)?;
    if as_json {
        println!("{}", json!({"worker": worker, "version": a.number}));
    } else {
        println!("{worker} now uses {}", number_name(a.number));
    }
    Ok(())
}

/// Write a model, with an add-on or without, for other programs into the new
/// folder `out`. Returns the file.
pub fn write_gguf(
    store: &Store,
    model: &str,
    adapter: Option<PathBuf>,
    format: Format,
    name: &str,
    out: &Path,
) -> Result<PathBuf> {
    let dir = store.path(model)?;
    let addon = adapter
        .map(|a| Adapter::load(&a, &Config::load(&dir)?))
        .transpose()?;
    std::fs::create_dir(out)
        .with_context(|| format!("creating the new folder {}", out.display()))?;
    let weights = "model.gguf";
    let file = out.join(weights);
    gguf::write(&dir, addon.as_ref(), format, name, &file)?;
    std::fs::write(out.join("Modelfile"), gguf::modelfile(&dir, weights)?)?;
    // Licences ask that their text travels with the weights.
    if dir.join("LICENSE").is_file() {
        std::fs::copy(dir.join("LICENSE"), out.join("LICENSE"))?;
    }
    Ok(file)
}

/// The version of a worker that is in use, with 8 bits. Returns its size.
pub fn export(home: &Path, store: &Store, worker: &str, out: &Path) -> Result<u64> {
    let v = active(home, worker)?;
    let file = write_gguf(
        store,
        &v.model,
        v.adapter,
        Format::from_bits(8)?,
        worker,
        out,
    )?;
    Ok(file.metadata()?.len())
}

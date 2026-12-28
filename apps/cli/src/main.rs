mod corrections;
mod workers;

use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use engine::{
    Answer, Chat, Device, Model, SamplerConfig, Tokenizer,
    adapter::Shape,
    chat,
    store::{Manifest, Store},
    train::{Settings, Trainer, schedule},
};
use learn::Corrections;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    ops::ControlFlow,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

#[derive(Parser)]
#[command(name = "nightshift", version, about = "AI workers you own")]
struct Cli {
    /// Print results as JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show whether this computer is ready
    Doctor,
    /// Manage local models
    Models {
        #[command(subcommand)]
        command: Models,
    },
    /// Ask a local model one question. Never uses the network.
    Ask {
        prompt: String,
        #[arg(long, default_value = "qwen3-0.6b")]
        model: String,
        /// Ask this worker, using the version you kept
        #[arg(long, conflicts_with_all = ["model", "adapter"])]
        worker: Option<String>,
        #[arg(long, default_value_t = 256)]
        max_tokens: usize,
        /// Most tokens to keep in memory, prompt included
        #[arg(long, default_value_t = 4096)]
        context: usize,
        /// 0 always picks the most likely token
        #[arg(long, default_value_t = 0.0)]
        temperature: f32,
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// auto, cpu or gpu
        #[arg(long, default_value = "auto")]
        device: Device,
        /// Trained add-on to use with the model
        #[arg(long)]
        adapter: Option<PathBuf>,
    },
    /// Score a model on a folder of bug-fixing tasks with hidden tests
    Eval {
        #[arg(long)]
        suite: PathBuf,
        #[arg(long, default_value = "qwen3-0.6b")]
        model: String,
        /// auto, cpu or gpu
        #[arg(long, default_value = "auto")]
        device: Device,
        /// Trained add-on to use with the model
        #[arg(long)]
        adapter: Option<PathBuf>,
        /// Save the full report, answers included
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Create a worker or store a trained version for it
    Worker {
        #[command(subcommand)]
        command: workers::Command,
    },
    /// List a worker's versions; the one in use has a star
    Versions { worker: String },
    /// Start using a trained version
    Keep { worker: String, version: i64 },
    /// Go back to the version used before the last keep
    Undo { worker: String },
    /// Correct the last answer from `ask`. Saved on this computer only.
    Correct(corrections::CorrectArgs),
    /// Review, edit, approve, export or forget saved corrections
    Corrections {
        #[command(subcommand)]
        command: corrections::Command,
    },
    /// Train an add-on. Run again to continue after a stop.
    Train(TrainArgs),
}

#[derive(Args)]
struct TrainArgs {
    /// Learn from a folder or file of bug-fixing tasks
    #[arg(
        long,
        required_unless_present = "corrections",
        conflicts_with = "corrections"
    )]
    suite: Option<PathBuf>,
    /// Learn from your corrections: only those approved and allowed for training
    #[arg(long)]
    corrections: bool,
    #[arg(long, default_value = "qwen3-1.7b")]
    model: String,
    /// Folder for the checkpoint, log and finished add-on
    #[arg(long)]
    out: PathBuf,
    /// How many times to go through all tasks
    #[arg(long, default_value_t = 3)]
    passes: usize,
    #[arg(long, default_value_t = 4)]
    batch: usize,
    #[arg(long, default_value_t = 1e-4)]
    learning_rate: f32,
    #[arg(long, default_value_t = 16)]
    rank: usize,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Updates between checkpoints
    #[arg(long, default_value_t = 25)]
    save_every: u64,
    /// Stop after this many updates in total, keeping the checkpoint
    #[arg(long)]
    stop_at: Option<u64>,
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    device: Device,
}

#[derive(Subcommand)]
enum Models {
    /// Install a model, checking every file against its pinned digest
    Import {
        #[arg(long)]
        manifest: PathBuf,
        /// Read the files from this folder instead of downloading them
        #[arg(long)]
        from: Option<PathBuf>,
    },
    List,
    /// Re-check an installed model against its digests
    Verify {
        name: String,
    },
}

fn home() -> Result<PathBuf> {
    if let Some(h) = std::env::var_os("NIGHTSHIFT_HOME") {
        return Ok(h.into());
    }
    Ok(std::env::home_dir()
        .context("no home folder found; set NIGHTSHIFT_HOME")?
        .join(".nightshift"))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if json {
                eprintln!("{}", json!({ "error": format!("{e:#}") }));
            } else {
                eprintln!("error: {e:#}");
            }
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let home = home()?;
    let store = Store::new(&home);
    match cli.command {
        Cmd::Doctor => doctor(&store, cli.json),
        Cmd::Models { command } => match command {
            Models::Import { manifest, from } => {
                let m = Manifest::read(&manifest)?;
                let dir = store.import(&m, |f| -> Result<Box<dyn Read>> {
                    if let Some(from) = &from {
                        let p = from.join(&f.path);
                        let file = std::fs::File::open(&p)
                            .with_context(|| format!("opening {}", p.display()))?;
                        return Ok(Box::new(file));
                    }
                    ensure!(
                        m.source.starts_with("https://"),
                        "model source must use https"
                    );
                    eprintln!("downloading {} ({} MB)", f.path, f.size / 1_000_000);
                    let url = format!("{}/{}/{}", m.source, m.revision, f.path);
                    let body = ureq::get(&url)
                        .call()
                        .with_context(|| url.clone())?
                        .into_body();
                    Ok(Box::new(body.into_reader()))
                })?;
                if cli.json {
                    println!(
                        "{}",
                        json!({"installed": m.name, "path": dir, "license": m.license})
                    );
                } else {
                    println!("installed {} ({}) in {}", m.name, m.license, dir.display());
                }
                Ok(())
            }
            Models::List => {
                let all = store.list()?;
                if cli.json {
                    println!("{}", serde_json::to_string(&all)?);
                } else if all.is_empty() {
                    println!("no models installed");
                } else {
                    for m in all {
                        println!("{}\t{}\t{}", m.name, m.license, m.revision);
                    }
                }
                Ok(())
            }
            Models::Verify { name } => {
                store.verify(&name)?;
                if cli.json {
                    println!("{}", json!({"verified": name}));
                } else {
                    println!("{name} matches its pinned digests");
                }
                Ok(())
            }
        },
        Cmd::Ask {
            prompt,
            mut model,
            worker,
            max_tokens,
            context,
            temperature,
            seed,
            device,
            mut adapter,
        } => {
            if let Some(worker) = &worker {
                let active = workers::active(&home, worker)?;
                (model, adapter) = (active.model, active.adapter);
            }
            let sampling = SamplerConfig {
                temperature,
                top_p: 0.8,
                top_k: 20,
                seed,
            };
            let mut chat = open_chat(&store, &model, device, context, adapter.as_deref())?;
            let answer = ask(&mut chat, &prompt, max_tokens, sampling, cli.json)?;
            corrections::remember(&home, &model, &prompt, &answer.text)
        }
        Cmd::Eval {
            suite,
            model,
            device,
            adapter,
            out,
        } => {
            let mut chat = open_chat(&store, &model, device, 2048, adapter.as_deref())?;
            let about = json!({"model": model, "adapter": adapter, "suite": suite});
            evaluate(&mut chat, &suite, about, out.as_deref(), cli.json)
        }
        Cmd::Worker { command } => workers::run(&home, &store, command, cli.json),
        Cmd::Versions { worker } => workers::versions(&home, &worker, cli.json),
        Cmd::Keep { worker, version } => workers::keep(&home, &worker, version, cli.json),
        Cmd::Undo { worker } => workers::undo(&home, &worker, cli.json),
        Cmd::Correct(args) => corrections::correct(&home, &args, cli.json),
        Cmd::Corrections { command } => corrections::run(&home, command, cli.json),
        Cmd::Train(args) => train(&home, &store, &args, cli.json),
    }
}

fn open_chat(
    store: &Store,
    name: &str,
    device: Device,
    context: usize,
    adapter: Option<&Path>,
) -> Result<Chat> {
    let chat = Chat::load(&store.path(name)?, device, context, adapter)?;
    if let Some(note) = &chat.note {
        eprintln!("{note}");
    }
    Ok(chat)
}

fn ask(
    chat: &mut Chat,
    prompt: &str,
    max_tokens: usize,
    sampling: SamplerConfig,
    json: bool,
) -> Result<Answer> {
    let a = chat.ask(prompt, max_tokens, sampling, |text| {
        let mut out = std::io::stdout();
        if !json && (write!(out, "{text}").is_err() || out.flush().is_err()) {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })?;
    if json {
        println!("{}", serde_json::to_string(&a)?);
    } else {
        println!();
        eprintln!(
            "[{} tokens, first after {:.1}s, then {:.1}/s, on {}]",
            a.output_tokens,
            a.first_token_ms as f64 / 1000.0,
            a.tokens_per_second,
            chat.device()
        );
    }
    Ok(a)
}

fn evaluate(
    chat: &mut Chat,
    suite: &Path,
    mut report: serde_json::Value,
    out: Option<&Path>,
    json: bool,
) -> Result<()> {
    let tasks = eval::load_suite(suite)?;
    let runner = eval::Runner::new()?;
    let greedy = SamplerConfig {
        temperature: 0.0,
        top_p: 1.0,
        top_k: 1,
        seed: 0,
    };
    let mut results = Vec::new();
    let mut passed = 0;
    for t in &tasks {
        let a = chat.ask(&t.prompt(), 400, greedy, |_| ControlFlow::Continue(()))?;
        let code = eval::extract_code(&a.text);
        let outcome = match code {
            None => eval::Outcome::NoCode,
            Some(c) => runner.score(c, &t.tests)?,
        };
        // Tells "tried and got it wrong" apart from "changed nothing".
        let squash = |s: &str| s.split_whitespace().collect::<String>();
        let unchanged = code.is_some_and(|c| squash(c) == squash(&t.buggy));
        passed += usize::from(outcome == eval::Outcome::Passed);
        eprintln!(
            "{:<16} {outcome:?}{}",
            t.name,
            if unchanged { " (unchanged)" } else { "" }
        );
        results
            .push(json!({"task": t.name, "outcome": outcome, "unchanged": unchanged, "answer": a}));
    }
    report["device"] = json!(chat.device());
    report["decoding"] = json!("greedy");
    report["passed"] = json!(passed);
    report["total"] = json!(tasks.len());
    report["results"] = json!(results);
    if let Some(p) = out {
        std::fs::write(p, serde_json::to_vec_pretty(&report)?)?;
    }
    if json {
        println!("{report}");
    } else {
        println!("{passed}/{} fixed", tasks.len());
    }
    Ok(())
}

fn train(home: &Path, store: &Store, a: &TrainArgs, json: bool) -> Result<()> {
    let dir = store.path(&a.model)?;
    let tokenizer = Tokenizer::load(&dir.join("tokenizer.json"))?;
    let mut used = Vec::new();
    let pairs: Vec<(String, String)> = match &a.suite {
        Some(suite) => eval::load_suite(suite)?
            .iter()
            .map(|t| (t.prompt(), t.answer()))
            .collect(),
        None => Corrections::open(home)?
            .for_training()?
            .into_iter()
            .map(|c| {
                used.push(c.id);
                (c.prompt, c.right)
            })
            .collect(),
    };
    ensure!(
        !pairs.is_empty(),
        "nothing to learn from: approve a correction with --allow-training first"
    );
    let examples = pairs
        .iter()
        .map(|(question, answer)| chat::example(&tokenizer, question, answer))
        .collect::<Result<Vec<_>>>()?;
    let longest = examples.iter().map(|e| e.tokens.len()).max().unwrap_or(0);
    let plan = schedule(examples.len(), a.batch, a.passes, a.seed);

    // Everything that decides the result, so a resumed run cannot mix inputs.
    let installed = store.list()?.into_iter().find(|m| m.name == a.model);
    let inputs = json!([installed, examples, a.batch, a.passes]).to_string();
    let settings = Settings {
        shape: Shape {
            rank: a.rank,
            alpha: 2.0 * a.rank as f32,
        },
        seed: a.seed,
        learning_rate: a.learning_rate,
        weight_decay: 0.01,
        max_grad_norm: 1.0,
        inputs: format!("{:x}", Sha256::digest(inputs)),
    };
    std::fs::create_dir_all(&a.out)?;
    let checkpoint = a.out.join("checkpoint.safetensors");
    let model = Model::load(&dir)?;
    let mut trainer = if checkpoint.exists() {
        let t = Trainer::resume(model, settings, &checkpoint)?;
        eprintln!("continuing after update {}", t.steps_done());
        t
    } else {
        Trainer::new(model, settings)?
    };
    if !used.is_empty() {
        let run = std::path::absolute(&a.out)?.display().to_string();
        Corrections::open(home)?.record_use(&run, &used)?;
    }
    let mut device = "CPU".to_string();
    if a.device != Device::Cpu {
        match trainer.use_gpu(longest) {
            Ok(name) => device = name,
            Err(e) if a.device == Device::Gpu => return Err(e),
            Err(e) => eprintln!("using the CPU: {e:#}"),
        }
    }
    eprintln!(
        "{} examples, {} tokens in all, longest {longest}, {} updates, on {device}",
        examples.len(),
        examples.iter().map(|e| e.tokens.len()).sum::<usize>(),
        plan.len()
    );
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(a.out.join("log.jsonl"))?;
    let end = a.stop_at.map_or(plan.len(), |n| plan.len().min(n as usize));
    let start = std::time::Instant::now();
    let first = trainer.steps_done() as usize;
    for (i, picks) in plan.iter().enumerate().take(end).skip(first) {
        let batch: Vec<_> = picks.iter().map(|p| examples[*p].clone()).collect();
        let s = trainer.step(&batch)?;
        writeln!(
            log,
            "{}",
            json!({"update": s.number, "loss": s.loss, "grad_norm": s.grad_norm,
                   "seconds": start.elapsed().as_secs_f64()})
        )?;
        let left = start.elapsed().as_secs_f64() / (i + 1 - first) as f64 * (end - i - 1) as f64;
        eprintln!(
            "update {}/{} loss {:.4}, about {:.0} min left",
            s.number,
            plan.len(),
            s.loss,
            left / 60.0
        );
        if s.number % a.save_every.max(1) == 0 || i + 1 == end {
            trainer.save(&checkpoint)?;
        }
    }
    let finished = trainer.steps_done() as usize == plan.len();
    let adapter = a.out.join("adapter.safetensors");
    if finished {
        trainer.adapter().save(&adapter)?;
    }
    if json {
        println!(
            "{}",
            json!({"finished": finished, "updates": trainer.steps_done(), "device": device,
                   "adapter": finished.then_some(&adapter)})
        );
    } else if finished {
        println!("trained add-on saved to {}", adapter.display());
    } else {
        println!(
            "stopped after update {}; run again to continue",
            trainer.steps_done()
        );
    }
    Ok(())
}

fn doctor(store: &Store, json: bool) -> Result<()> {
    let text = |cmd: &str, args: &[&str]| {
        Command::new(cmd)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let chip = text("sysctl", &["-n", "machdep.cpu.brand_string"]);
    let memory = text("sysctl", &["-n", "hw.memsize"]).and_then(|s| s.parse::<u64>().ok());
    let cargo = text("cargo", &["--version"]);
    let sandbox = std::path::Path::new("/usr/bin/sandbox-exec").exists();
    let models: Vec<String> = store.list()?.into_iter().map(|m| m.name).collect();
    if json {
        println!(
            "{}",
            json!({"os": std::env::consts::OS, "arch": std::env::consts::ARCH, "chip": chip,
                   "memory_bytes": memory, "cargo": cargo, "native_sandbox": sandbox,
                   "models": models, "ready": !models.is_empty()})
        );
        return Ok(());
    }
    let show = |v: Option<String>| v.unwrap_or_else(|| "not found".into());
    println!(
        "system   {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("chip     {}", show(chip));
    println!(
        "memory   {}",
        show(memory.map(|b| format!("{} GB", b >> 30)))
    );
    println!("cargo    {}", show(cargo));
    println!(
        "sandbox  {}",
        if sandbox { "available" } else { "not found" }
    );
    if models.is_empty() {
        println!(
            "models   none; run `nightshift models import --manifest fixtures/qwen3-0.6b.json`"
        );
    } else {
        println!("models   {}", models.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_combine_as_documented() {
        let ok = |line: &str| Cli::try_parse_from(line.split(' ')).is_ok();
        assert!(ok("n train --corrections --out x --passes 2 --rank 8"));
        assert!(ok("n train --suite s --out x --seed 3"));
        assert!(!ok("n train --out x"));
        assert!(!ok("n train --suite s --corrections --out x"));
        assert!(ok("n correct --answer a --why b --family c --language d"));
        assert!(ok("n correct --answer-file f --why b"));
        assert!(!ok("n correct --why b"));
        assert!(!ok("n correct --answer a --answer-file f"));
        assert!(ok("n ask hi --worker dev --max-tokens 5"));
        assert!(!ok("n ask hi --worker dev --model m"));
    }
}

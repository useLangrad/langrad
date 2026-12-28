//! Runs the trainer on a data source, with checkpoints and pauses.

use anyhow::{Result, ensure};
use clap::Args;
use engine::{
    Device, Model, Tokenizer,
    adapter::Shape,
    chat,
    store::Store,
    train::{Example, Settings, Trainer, schedule},
};
use learn::Corrections;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// Choices that shape the training itself.
#[derive(Args, Clone)]
pub struct Recipe {
    /// How many times to go through all examples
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
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    pub device: Device,
}

#[derive(Args)]
pub struct TrainArgs {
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
    /// Stop after this many updates in total, keeping the checkpoint
    #[arg(long)]
    stop_at: Option<u64>,
    #[command(flatten)]
    recipe: Recipe,
}

/// Questions with their right answers, and the corrections they came from.
pub struct Lessons {
    pub pairs: Vec<(String, String)>,
    pub corrections: Vec<i64>,
}

impl Lessons {
    pub fn from_corrections(home: &Path) -> Result<Self> {
        let all = Corrections::open(home)?.for_training()?;
        ensure!(
            !all.is_empty(),
            "nothing to learn from: approve a correction with --allow-training first"
        );
        Ok(Self {
            corrections: all.iter().map(|c| c.id).collect(),
            pairs: all.into_iter().map(|c| (c.prompt, c.right)).collect(),
        })
    }
}

/// Training that is fully decided but not started.
pub struct Job {
    model: PathBuf,
    examples: Vec<Example>,
    plan: Vec<Vec<usize>>,
    settings: Settings,
    recipe: Recipe,
    corrections: Vec<i64>,
}

pub struct Progress {
    pub updates: u64,
    pub device: String,
    /// The finished add-on, or why training stopped before the end.
    pub state: Result<PathBuf, String>,
}

impl Job {
    pub fn new(store: &Store, model: &str, lessons: Lessons, recipe: &Recipe) -> Result<Self> {
        let dir = store.path(model)?;
        let tokenizer = Tokenizer::load(&dir.join("tokenizer.json"))?;
        let examples = lessons
            .pairs
            .iter()
            .map(|(question, answer)| chat::example(&tokenizer, question, answer))
            .collect::<Result<Vec<_>>>()?;
        // Everything that decides the result, so a resumed run cannot mix inputs.
        let installed = store.list()?.into_iter().find(|m| m.name == model);
        let inputs = json!([installed, examples, recipe.batch, recipe.passes]).to_string();
        Ok(Self {
            plan: schedule(examples.len(), recipe.batch, recipe.passes, recipe.seed),
            settings: Settings {
                shape: Shape {
                    rank: recipe.rank,
                    alpha: 2.0 * recipe.rank as f32,
                },
                seed: recipe.seed,
                learning_rate: recipe.learning_rate,
                weight_decay: 0.01,
                max_grad_norm: 1.0,
                inputs: format!("{:x}", Sha256::digest(inputs)),
            },
            model: dir,
            examples,
            recipe: recipe.clone(),
            corrections: lessons.corrections,
        })
    }

    /// A name that changes when the data, model or any setting does.
    pub fn id(&self) -> Result<String> {
        let all = serde_json::to_vec(&self.settings)?;
        Ok(format!("{:x}", Sha256::digest(all))[..12].to_string())
    }

    /// Train in `out`, continuing from its checkpoint if there is one. Saves
    /// and stops as soon as `pause` gives a reason.
    pub fn run(
        &self,
        home: &Path,
        out: &Path,
        mut pause: impl FnMut(u64) -> Option<String>,
    ) -> Result<Progress> {
        std::fs::create_dir_all(out)?;
        let checkpoint = out.join("checkpoint.safetensors");
        let model = Model::load(&self.model)?;
        let settings = self.settings.clone();
        let mut trainer = if checkpoint.exists() {
            let t = Trainer::resume(model, settings, &checkpoint)?;
            eprintln!("continuing after update {}", t.steps_done());
            t
        } else {
            Trainer::new(model, settings)?
        };
        if !self.corrections.is_empty() {
            let run = std::path::absolute(out)?.display().to_string();
            Corrections::open(home)?.record_use(&run, &self.corrections)?;
        }
        let tokens = |e: &Example| e.tokens.len();
        let longest = self.examples.iter().map(tokens).max().unwrap_or(0);
        let mut device = "CPU".to_string();
        if self.recipe.device != Device::Cpu {
            match trainer.use_gpu(longest) {
                Ok(name) => device = name,
                Err(e) if self.recipe.device == Device::Gpu => return Err(e),
                Err(e) => eprintln!("using the CPU: {e:#}"),
            }
        }
        let total = self.plan.len();
        eprintln!(
            "{} examples, {} tokens in all, longest {longest}, {total} updates, on {device}",
            self.examples.len(),
            self.examples.iter().map(tokens).sum::<usize>(),
        );
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(out.join("log.jsonl"))?;
        let start = std::time::Instant::now();
        let first = trainer.steps_done() as usize;
        for (i, picks) in self.plan.iter().enumerate().skip(first) {
            if let Some(reason) = pause(trainer.steps_done()) {
                trainer.save(&checkpoint)?;
                return Ok(Progress {
                    updates: trainer.steps_done(),
                    device,
                    state: Err(reason),
                });
            }
            let batch: Vec<_> = picks.iter().map(|p| self.examples[*p].clone()).collect();
            let s = trainer.step(&batch)?;
            let seconds = start.elapsed().as_secs_f64();
            writeln!(
                log,
                "{}",
                json!({"update": s.number, "loss": s.loss, "grad_norm": s.grad_norm,
                       "seconds": seconds})
            )?;
            let left = seconds / (i + 1 - first) as f64 * (total - i - 1) as f64;
            eprintln!(
                "update {}/{total} loss {:.4}, about {:.0} min left",
                s.number,
                s.loss,
                left / 60.0
            );
            if s.number % self.recipe.save_every.max(1) == 0 || i + 1 == total {
                trainer.save(&checkpoint)?;
            }
        }
        let adapter = out.join("adapter.safetensors");
        trainer.adapter().save(&adapter)?;
        Ok(Progress {
            updates: trainer.steps_done(),
            device,
            state: Ok(adapter),
        })
    }
}

pub fn train(home: &Path, store: &Store, a: &TrainArgs, as_json: bool) -> Result<()> {
    let lessons = match &a.suite {
        Some(suite) => Lessons {
            pairs: eval::load_suite(suite)?
                .iter()
                .map(|t| (t.prompt(), t.answer()))
                .collect(),
            corrections: Vec::new(),
        },
        None => Lessons::from_corrections(home)?,
    };
    let job = Job::new(store, &a.model, lessons, &a.recipe)?;
    let p = job.run(home, &a.out, |done| {
        (a.stop_at.is_some_and(|n| done >= n)).then(|| "asked to stop here".to_string())
    })?;
    if as_json {
        println!(
            "{}",
            json!({"finished": p.state.is_ok(), "updates": p.updates, "device": p.device,
                   "adapter": p.state.ok()})
        );
    } else {
        match p.state {
            Ok(adapter) => println!("trained add-on saved to {}", adapter.display()),
            Err(_) => println!("stopped after update {}; run again to continue", p.updates),
        }
    }
    Ok(())
}

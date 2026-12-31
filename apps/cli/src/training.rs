//! Runs the trainer on a data source, with checkpoints and pauses.

use anyhow::{Context, Result, ensure};
use clap::Args;
use engine::{
    Config, Device, Model, Tokenizer,
    adapter::{Adapter, Shape},
    chat,
    store::Store,
    train::{Example, Settings, Trainer, schedule},
};
use learn::Corrections;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// Everyday conversations, none of them from a test. While a model learns, it
/// is held to what it predicted here before.
const ORDINARY: &str = include_str!("../../../fixtures/ordinary.jsonl");

/// Updates allowed at most for a handful of corrections, which end much sooner
/// when all of them are learned.
const FEW: usize = 80;

/// With more to learn from, up to ten passes, as long as they take no more
/// updates than this. On 68 examples ten passes got all seven unseen ones
/// right, five passes three.
const SOME: usize = 400;

/// Choices that shape the training itself.
#[derive(Args, Clone)]
pub struct Recipe {
    /// How many times to go through all examples at most. If left out: 3 to
    /// 10, or more for a handful of corrections
    #[arg(long)]
    passes: Option<usize>,
    /// Stop after a pass once every answer is learned this well; 0 never stops
    /// early
    #[arg(long, default_value_t = 0.05)]
    learned_below: f32,
    /// Ordinary conversations beside each update, so that other answers stay
    /// as they are; 0 for none
    #[arg(long, default_value_t = 3)]
    pub(crate) rehearse: usize,
    #[arg(long, default_value_t = 4)]
    batch: usize,
    #[arg(long, default_value_t = 1e-4)]
    learning_rate: f32,
    #[arg(long, default_value_t = 16)]
    rank: usize,
    #[arg(long, default_value_t = 1)]
    pub(crate) seed: u64,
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
    /// Whether they are the person's own: few of them are repeated more often
    pub own: bool,
    /// Examples of the person that are never trained on, to test with
    pub unseen: Vec<(String, String)>,
}

impl Default for Recipe {
    /// The same values as on the command line.
    fn default() -> Self {
        #[derive(clap::Parser)]
        struct Alone {
            #[command(flatten)]
            recipe: Recipe,
        }
        <Alone as clap::Parser>::parse_from([""]).recipe
    }
}

/// A question corrected again replaces its earlier correction: learning both
/// answers at once is impossible.
fn newest(all: Vec<((String, String), i64)>) -> Vec<((String, String), i64)> {
    let again = |i: usize| all[i + 1..].iter().any(|l| l.0.0 == all[i].0.0);
    let kept = (0..all.len()).filter(|i| !again(*i));
    kept.map(|i| all[i].clone()).collect()
}

impl Lessons {
    /// What this worker may learn from; without a name, what all may.
    pub fn from_corrections(home: &Path, worker: &str) -> Result<Self> {
        let db = Corrections::open(home)?;
        let mut all = db.for_training(worker)?;
        // One that the engine refuses must not stop the others.
        all.retain(|c| engine::script::offered(&c.prompt) && engine::script::offered(&c.right));
        ensure!(
            !all.is_empty(),
            "nothing to learn from: approve a correction with --allow-training first"
        );
        let all = all.into_iter().map(|c| ((c.prompt, c.right), c.id));
        let (pairs, corrections): (Vec<(String, String)>, _) =
            newest(all.collect()).into_iter().unzip();
        let mut unseen = db.aside(worker)?;
        unseen.retain(|c| !pairs.iter().any(|(q, _)| *q == c.prompt));
        Ok(Self {
            pairs,
            corrections,
            own: true,
            unseen: unseen.into_iter().map(|c| (c.prompt, c.right)).collect(),
        })
    }
}

/// Training that is fully decided but not started.
pub struct Job {
    model: PathBuf,
    examples: Vec<Example>,
    /// Conversations to stay the same on, in the order they are used
    ordinary: Vec<Example>,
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
        let limit = Config::load(&dir)?.max_position_embeddings;
        let ordinary = ordinary(&tokenizer, limit, recipe)?;
        let updates = examples.len().div_ceil(recipe.batch.max(1)).max(1);
        let few = if !lessons.own {
            0
        } else {
            FEW.div_ceil(updates)
        };
        let some = if !lessons.own {
            3
        } else {
            (SOME / updates).clamp(3, 10)
        };
        let passes = recipe.passes.unwrap_or(few.max(some));
        // Everything that decides the result, so a resumed run cannot mix inputs.
        let installed = store.list()?.into_iter().find(|m| m.name == model);
        let inputs = json!([
            installed,
            examples,
            ordinary,
            recipe.batch,
            passes,
            recipe.rehearse,
            recipe.learned_below
        ])
        .to_string();
        Ok(Self {
            plan: schedule(examples.len(), recipe.batch, passes, recipe.seed),
            ordinary,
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

    /// The most updates it can take.
    pub fn longest(&self) -> usize {
        self.plan.len()
    }

    /// The conversations to rehearse with one update; all get their turn.
    fn beside(&self, update: usize) -> Vec<Example> {
        let all = self.ordinary.iter().cycle();
        let first = update * self.recipe.rehearse % self.ordinary.len().max(1);
        all.skip(first)
            .take(self.recipe.rehearse)
            .cloned()
            .collect()
    }

    /// Whether every example is learned well enough. Looks until the first one
    /// that is not.
    fn known(&self, trainer: &Trainer) -> Result<bool> {
        for some in self.examples.chunks(self.recipe.batch.max(1)) {
            let losses = trainer.losses(some)?;
            if !losses.iter().all(|l| *l < self.recipe.learned_below) {
                return Ok(false);
            }
        }
        Ok(true)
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
        let both = self.examples.iter().chain(&self.ordinary);
        let longest = both.map(tokens).max().unwrap_or(0);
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
        let pass = self.examples.len().div_ceil(self.recipe.batch.max(1));
        for (i, picks) in self.plan.iter().enumerate().skip(first) {
            // Looks at the model as it is now, so a resumed run ends at the
            // same update.
            if i > 0 && i % pass == 0 && self.known(&trainer)? {
                eprintln!("every answer is learned after {i} updates");
                break;
            }
            if let Some(reason) = pause(trainer.steps_done()) {
                trainer.save(&checkpoint)?;
                return Ok(Progress {
                    updates: trainer.steps_done(),
                    device,
                    state: Err(reason),
                });
            }
            let batch: Vec<_> = picks.iter().map(|p| self.examples[*p].clone()).collect();
            let s = trainer.step(&batch, &self.beside(i))?;
            let seconds = start.elapsed().as_secs_f64();
            writeln!(
                log,
                "{}",
                json!({"update": s.number, "loss": s.loss, "drift": s.drift, "grad_norm": s.grad_norm,
                       "seconds": seconds})
            )?;
            let left = seconds / (i + 1 - first) as f64 * (total - i - 1) as f64;
            eprintln!(
                "update {}/{total} loss {:.4}, others moved {:.4}, at most {:.0} min left",
                s.number,
                s.loss,
                s.drift,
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

/// How far a model is off, on average, from the right answers of `pairs`: the
/// loss for each token. Lower is better.
pub fn off_by(
    dir: &Path,
    adapter: Option<&Path>,
    pairs: &[(String, String)],
    device: Device,
) -> Result<f32> {
    let tokenizer = Tokenizer::load(&dir.join("tokenizer.json"))?;
    let examples = pairs
        .iter()
        .map(|(q, a)| chat::example(&tokenizer, q, a))
        .collect::<Result<Vec<_>>>()?;
    let settings = Settings {
        shape: Shape {
            rank: 1,
            alpha: 1.0,
        },
        seed: 0,
        learning_rate: 1.0,
        weight_decay: 0.0,
        max_grad_norm: 1.0,
        inputs: String::new(),
    };
    // A new add-on changes nothing until it is trained.
    let mut trainer = Trainer::new(Model::load(dir)?, settings)?;
    if let Some(a) = adapter {
        trainer.model.adapter = Some(Adapter::load(a, &trainer.model.config)?);
    }
    let longest = examples.iter().map(|e| e.tokens.len()).max().unwrap_or(0);
    if device != Device::Cpu
        && let Err(e) = trainer.use_gpu(longest)
        && device == Device::Gpu
    {
        return Err(e);
    }
    let mut sum = 0.0;
    for some in examples.chunks(4) {
        sum += trainer.losses(some)?.iter().sum::<f32>();
    }
    Ok(sum / examples.len().max(1) as f32)
}

/// The ordinary conversations that fit this model, in an order set by the seed.
fn ordinary(t: &Tokenizer, limit: usize, recipe: &Recipe) -> Result<Vec<Example>> {
    if recipe.rehearse == 0 {
        return Ok(Vec::new());
    }
    let mut all = Vec::new();
    for line in ORDINARY.lines() {
        let said: Value = serde_json::from_str(line)?;
        let text = |k: &str| said[k].as_str().context("a damaged conversation");
        let example = chat::example(t, text("question")?, text("answer")?)?;
        if example.tokens.len() <= limit {
            all.push(example);
        }
    }
    let order = schedule(all.len(), 1, 1, recipe.seed).concat();
    Ok(order.into_iter().map(|i| all[i].clone()).collect())
}

pub fn train(home: &Path, store: &Store, a: &TrainArgs, as_json: bool) -> Result<()> {
    let lessons = match &a.suite {
        Some(suite) => Lessons {
            pairs: eval::load_suite(suite)?
                .iter()
                .map(|t| (t.prompt(), t.answer()))
                .collect(),
            corrections: Vec::new(),
            own: false,
            unseen: Vec::new(),
        },
        None => Lessons::from_corrections(home, "")?,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_correction_of_a_question_counts() {
        let one = |q: &str, a: &str, id| ((q.to_string(), a.to_string()), id);
        let all = vec![one("a", "old", 1), one("b", "x", 2), one("a", "new", 3)];
        assert_eq!(newest(all), [one("b", "x", 2), one("a", "new", 3)]);
    }

    #[test]
    fn every_conversation_gets_its_turn() {
        assert_eq!(ORDINARY.lines().count() % Recipe::default().rehearse, 0);
        assert_eq!(Recipe::default().batch, 4);
    }
}

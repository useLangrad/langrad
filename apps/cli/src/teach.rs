//! Learning right now: train on the allowed corrections, look whether they are
//! known and other answers still right, and offer the result as a new version.
//! As after a night, nothing is used before the person keeps it.

use crate::{
    exam, examples, night,
    training::{Job, Lessons, Recipe, off_by},
    workers::{self, number_name},
};
use anyhow::{Result, bail};
use clap::Args;
use engine::{Chat, Device, store::Store};
use eval::skills::{self, damaged};
use learn::versions::Workers;
use serde_json::{Value, json};
use std::{
    fs,
    ops::ControlFlow,
    path::{Path, PathBuf},
};

/// Every so many of the general questions are asked, to keep it short.
const EVERY: usize = 4;

/// Of many corrections, only this many of the newest are asked again.
const ASKED: usize = 20;

/// Of the examples it never saw, this many are measured, and as many of those
/// with an answer this short are asked: longer ones can be right in many words.
const TESTED: usize = 50;
const SHORT: usize = 60;

#[derive(Args)]
pub struct TeachArgs {
    worker: String,
    /// First add the examples in this file: .jsonl, .json or .csv
    #[arg(long)]
    from: Option<PathBuf>,
    #[command(flatten)]
    recipe: Recipe,
}

pub struct Teacher<'a> {
    pub home: &'a Path,
    pub store: &'a Store,
    pub recipe: &'a Recipe,
}

impl Teacher<'_> {
    /// `say` hears how far it is. `stop` ends the work; training continues from
    /// there the next time.
    pub fn teach(
        &self,
        worker: &str,
        mut say: impl FnMut(Value),
        stop: impl Fn() -> bool,
    ) -> Result<Value> {
        let _lock = night::alone(self.home)?;
        let old = workers::active(self.home, worker)?;
        let lessons = Lessons::from_corrections(self.home, worker)?;
        let folder = self.home.join(format!("workers/{worker}"));
        let learned = self.learn(
            &old.model,
            old.adapter.as_ref(),
            lessons,
            &folder,
            &mut say,
            stop,
        )?;
        let r = keep_for(
            self.home,
            worker,
            old.number,
            &learned.trained,
            learned.result,
        )?;
        // The version is safe, so the working files can go.
        fs::remove_dir_all(&learned.work)?;
        Ok(r)
    }

    /// Train and test in a folder of its own inside `folder`. What comes out
    /// belongs to no worker yet.
    pub fn learn(
        &self,
        model: &str,
        old: Option<&PathBuf>,
        lessons: Lessons,
        folder: &Path,
        mut say: impl FnMut(Value),
        stop: impl Fn() -> bool,
    ) -> Result<Learned> {
        let unseen = lessons.unseen.clone();
        // The person is waiting for the newest ones.
        let first = lessons.pairs.len().saturating_sub(ASKED);
        let taught = lessons.pairs[first..].to_vec();
        let total = taught.len();
        let job = Job::new(self.store, model, lessons, self.recipe)?;
        let work = folder.join(format!("teach-{}", job.id()?));
        let most = job.longest();
        let done = job.run(self.home, &work, |update| {
            say(json!({"update": update, "most": most}));
            stop().then(|| "stopped".to_string())
        })?;
        let Ok(trained) = done.state else {
            bail!("stopped")
        };
        say(json!({"checking": true}));
        let questions: Vec<_> = skills::questions().into_iter().step_by(EVERY).collect();
        let model = self.store.path(model)?;
        let load = |adapter: Option<&PathBuf>| {
            let adapter = adapter.map(PathBuf::as_path);
            Chat::load(&model, self.recipe.device, 2048, adapter)
        };
        let general = |chat: &mut Chat| -> Result<Vec<bool>> {
            let mut right = Vec::new();
            let ended = || stop().then(|| "stopped".to_string());
            match exam::general(chat, &questions, &mut right, ended)? {
                Some(_) => bail!("stopped"),
                None => Ok(right),
            }
        };
        let plain = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let short: Vec<_> = unseen
            .iter()
            .filter(|(_, right)| right.chars().count() <= SHORT)
            .take(ASKED)
            .collect();
        let exact = |chat: &mut Chat| -> Result<usize> {
            let mut same = 0;
            for (question, right) in &short {
                if stop() {
                    bail!("stopped");
                }
                let go_on = |_: &str| ControlFlow::Continue(());
                let answer = chat.ask(question, SHORT, exam::GREEDY, go_on)?.text;
                same += usize::from(plain(&answer) == plain(right));
            }
            Ok(same)
        };
        let tested = &unseen[..unseen.len().min(TESTED)];
        let off = |adapter: Option<&PathBuf>| -> Result<Option<f32>> {
            if tested.is_empty() || stop() {
                return Ok(None);
            }
            let adapter = adapter.map(PathBuf::as_path);
            off_by(&model, adapter, tested, self.recipe.device).map(Some)
        };
        // One after another: each needs the memory of the whole model.
        let (off_before, off_after) = (off(old)?, off(Some(&trained))?);
        let mut chat = load(old)?;
        let before = general(&mut chat)?;
        let same_before = exact(&mut chat)?;
        drop(chat);
        let mut chat = load(Some(&trained))?;
        let after = general(&mut chat)?;
        let same_after = exact(&mut chat)?;
        let (mut learned, mut newest) = (0, (String::new(), String::new()));
        for (question, right) in taught {
            if stop() {
                bail!("stopped");
            }
            let go_on = |_: &str| ControlFlow::Continue(());
            let answer = chat.ask(&question, 400, exam::GREEDY, go_on)?.text;
            learned += usize::from(plain(&answer) == plain(&right));
            newest = (question, answer);
        }
        let count = |r: &[bool]| r.iter().filter(|r| **r).count();
        let (old_right, new_right) = (count(&before), count(&after));
        let lost = before.iter().zip(&after).filter(|(b, a)| **b && !**a);
        let lost = lost.count();
        let gained = new_right + lost - old_right;
        let worse = damaged(lost, gained, questions.len(), night::luck(lost, gained));
        let note = format!(
            "taught, {} of {total} corrections known, general questions {old_right} before and {new_right} now, of {}",
            learned,
            questions.len()
        );
        let result = json!({"done": true, "note": note, "learned": learned, "total": total, "updates": done.updates,
                  "device": done.device, "question": newest.0, "answer": newest.1,
                  "general": {"before": old_right, "after": new_right,
                              "total": questions.len(), "damaged": worse},
                  "unseen": off_before.zip(off_after).map(|(b, a)| json!({
                      "examples": tested.len(), "before": b, "after": a,
                      "asked": short.len(), "same_before": same_before, "same_after": same_after}))});
        Ok(Learned {
            trained,
            work,
            result,
        })
    }
}

/// A finished add-on in its folder, and how it did
pub struct Learned {
    pub trained: PathBuf,
    pub work: PathBuf,
    pub result: Value,
}

/// Offer a trained add-on as a new version of the worker.
pub fn keep_for(
    home: &Path,
    worker: &str,
    using: i64,
    trained: &Path,
    mut result: Value,
) -> Result<Value> {
    let note = result["note"].as_str().unwrap_or("taught").to_string();
    result["version"] = json!(Workers::open(home)?.add(worker, trained, &note)?);
    result["worker"] = json!(worker);
    result["using"] = json!(using);
    Ok(result)
}

pub fn run(home: &Path, store: &Store, a: &TeachArgs, as_json: bool) -> Result<()> {
    if let Some(file) = &a.from {
        let added = examples::add_file(home, store, &a.worker, file)?;
        if !as_json {
            examples::tell(&added);
        }
    }
    let teacher = Teacher {
        home,
        store,
        recipe: &a.recipe,
    };
    let r = teacher.teach(&a.worker, |_| (), || false)?;
    if as_json {
        println!("{r}");
    } else {
        tell(&r);
    }
    Ok(())
}

pub fn tell(r: &Value) {
    let (w, n) = (r["worker"].as_str().unwrap_or_default(), &r["version"]);
    println!(
        "{w} knows {} of {} corrections after {} updates",
        r["learned"], r["total"], r["updates"]
    );
    if let (Some(q), Some(answer)) = (r["question"].as_str(), r["answer"].as_str()) {
        println!("\n> {q}\n{answer}\n");
    }
    let u = &r["unseen"];
    if !u.is_null() {
        println!(
            "Your {} examples it never saw: off by {:.2} before, {:.2} now (lower is better)",
            u["examples"],
            u["before"].as_f64().unwrap_or_default(),
            u["after"].as_f64().unwrap_or_default()
        );
        if u["asked"] != json!(0) {
            println!(
                "  answered word for word as in your file: {} of {} before, {} now",
                u["same_before"], u["asked"], u["same_after"]
            );
        }
    }
    let g = &r["general"];
    println!(
        "General questions: {} of {} right before, {} now",
        g["before"], g["total"], g["after"]
    );
    if g["damaged"] == json!(true) {
        println!("Warning: this training made other answers worse.");
    }
    let using = number_name(r["using"].as_i64().unwrap_or(0));
    println!("\nYou decide. Until then, {w} uses {using}.");
    println!("  use it      langrad keep {w} {n}");
    println!("  refuse it   langrad reject {w} {n}");
}

/// The recipe of the window: every setting at its normal value.
pub fn normal(device: Device) -> Recipe {
    let mut recipe = Recipe::default();
    recipe.device = device;
    recipe
}

//! Overnight learning: train on allowed corrections when the computer is free,
//! compare old and new on tasks not used for training, and write a report.
//! The new version is never used until the person keeps it.

use crate::{
    conditions::{self, Rules},
    exam,
    training::{Job, Lessons, Recipe},
    workers::{self, number_name},
};
use anyhow::{Context, Result, ensure};
use clap::Args;
use engine::{Chat, store::Store};
use eval::{
    Task,
    skills::{self, damaged},
};
use learn::{
    Corrections,
    versions::{Version, Workers},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime},
};

const BUILT_IN: &str = include_str!("../../../fixtures/learning/exam.jsonl");

#[derive(Args)]
pub struct NightArgs {
    worker: String,
    /// Tasks for comparing the old and new version; 60 small Rust bugs if left
    /// out
    #[arg(long)]
    suite: Option<PathBuf>,
    /// Do nothing if the last night already learned the same corrections
    #[arg(long)]
    only_if_new: bool,
    /// Wait until nobody has used the computer for this long. 0 does not wait.
    #[arg(long, default_value_t = 10)]
    idle_minutes: u64,
    /// End when the program that started this one closes its input
    #[arg(long, hide = true)]
    until_closed: bool,
    /// Also run without the charger
    #[arg(long)]
    on_battery: bool,
    #[command(flatten)]
    recipe: Recipe,
}

#[derive(Serialize, Deserialize)]
struct Report {
    worker: String,
    /// Identifies what was learned and how
    #[serde(default)]
    job: String,
    started: u64,
    ended: u64,
    device: String,
    learned_from: usize,
    corrections_not_allowed: usize,
    /// Tasks left out because a correction contains their code
    tasks_left_out: usize,
    pauses: Vec<String>,
    old_version: i64,
    new_version: i64,
    old_passed: usize,
    new_passed: usize,
    total: usize,
    newly_fixed: Vec<String>,
    newly_broken: Vec<String>,
    /// Chance of a result at least this good if nothing had really changed
    luck: f64,
    verdict: String,
    /// General questions, answered right before and after; missing in reports
    /// of older versions
    #[serde(default)]
    general: Option<General>,
}

#[derive(Serialize, Deserialize)]
struct General {
    old_right: usize,
    new_right: usize,
    total: usize,
    /// Questions the old version answered right and the new one does not
    lost: Vec<String>,
    damaged: bool,
}

/// Exact one-sided sign test on the tasks whose result changed.
pub fn luck(fixed: usize, broken: usize) -> f64 {
    let n = fixed + broken;
    // Terms of the binomial distribution, each made from the one before.
    let mut term = 0.5f64.powi(n as i32);
    let mut sum = 0.0;
    for k in 0..=n {
        if k >= fixed {
            sum += term;
        }
        term *= (n - k) as f64 / (k + 1) as f64;
    }
    sum.min(1.0)
}

fn verdict(old: usize, new: usize, luck: f64) -> &'static str {
    match () {
        _ if new < old => "worse",
        _ if new > old && luck < 0.05 => "better",
        _ => "not proven",
    }
}

/// Only one training at a time; the lock ends with the returned file.
pub fn alone(home: &Path) -> Result<fs::File> {
    let lock = fs::File::create(home.join("night.lock"))?;
    ensure!(lock.try_lock().is_ok(), "another training is already going");
    Ok(lock)
}

/// Drop tasks whose code appears in the training data: scoring well on them
/// would only show memory.
fn unseen(tasks: Vec<Task>, pairs: &[(String, String)]) -> Vec<Task> {
    let squash = |s: &str| s.split_whitespace().collect::<String>();
    let known: Vec<String> = pairs
        .iter()
        .map(|(q, a)| squash(q) + "\n" + &squash(a))
        .collect();
    tasks
        .into_iter()
        .filter(|t| {
            let (buggy, fixed) = (squash(&t.buggy), squash(&t.fixed));
            !known
                .iter()
                .any(|k| k.contains(&buggy) || k.contains(&fixed))
        })
        .collect()
}

fn seconds() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_secs())
}

pub fn run(home: &Path, store: &Store, a: &NightArgs, as_json: bool) -> Result<()> {
    if a.until_closed {
        crate::app::system::end_with_input(|| {});
    }
    let folder = home.join("workers").join(&a.worker);
    let old = workers::active(home, &a.worker)?;
    fs::create_dir_all(&folder)?;
    let _lock = alone(home)?;

    let lessons = Lessons::from_corrections(home, &a.worker)?;
    let learned_from = lessons.pairs.len();
    let db = Corrections::open(home)?;
    let mine = |c: &learn::Correction| c.worker.is_empty() && !c.may_train;
    let not_allowed = db.list()?.into_iter().filter(mine).count();
    let all = match &a.suite {
        Some(suite) => eval::load_suite(suite)?,
        None => eval::read_tasks(BUILT_IN)?,
    };
    let count = all.len();
    let tasks = unseen(all, &lessons.pairs);
    ensure!(
        !tasks.is_empty(),
        "every task is already in the corrections, so nothing can be compared"
    );
    let job = Job::new(store, &old.model, lessons, &a.recipe)?;
    let model = store.path(&old.model)?;
    if a.only_if_new
        && newest(home, &a.worker)?.is_some_and(|(_, r)| job.id().is_ok_and(|id| id == r.job))
    {
        println!("nothing new to learn since the last night");
        return Ok(());
    }

    // On the charger, keep the computer from sleeping until this program ends.
    let _ = Command::new("/usr/bin/caffeinate")
        .args(["-s", "-w", &std::process::id().to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let rules = Rules {
        idle_minutes: a.idle_minutes,
        on_battery: a.on_battery,
    };
    let blocked = |running| {
        if crate::app::system::paused(home) {
            return Some("you paused all work".into());
        }
        rules.blocked(&conditions::read(home), running)
    };
    // Reading the conditions takes a moment, so quick steps share one reading.
    let checked = Cell::new(None::<Instant>);
    let interrupted = || {
        if checked
            .get()
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return None;
        }
        checked.set(Some(Instant::now()));
        blocked(true)
    };
    let wait = || {
        let mut said = String::new();
        while let Some(reason) = blocked(false) {
            if reason != said {
                eprintln!("waiting: {reason}");
                said = reason;
            }
            std::thread::sleep(Duration::from_secs(10));
        }
    };
    let mut pauses = Vec::new();
    let mut note = |reason: String| {
        eprintln!("paused: {reason}; progress is saved");
        pauses.push(reason);
    };

    wait();
    let started = seconds()?;
    let work = folder.join(format!("night-{}", job.id()?));
    // Leaving `run` frees the memory, so a paused night does not slow the day.
    let (trained, device) = loop {
        let p = job.run(home, &work, |_| interrupted())?;
        match p.state {
            Ok(adapter) => break (adapter, p.device),
            Err(reason) => note(reason),
        }
        wait();
    };
    let questions = skills::questions();
    let mut score = |adapter: Option<&Path>| -> Result<(Vec<Value>, Vec<bool>)> {
        let (mut results, mut general) = (Vec::new(), Vec::new());
        loop {
            wait();
            let mut chat = Chat::load(&model, a.recipe.device, 2048, adapter)?;
            let stopped = match exam::sit(&mut chat, &tasks, &mut results, 1, interrupted)? {
                None => exam::general(&mut chat, &questions, &mut general, interrupted)?,
                stopped => stopped,
            };
            match stopped {
                None => return Ok((results, general)),
                Some(reason) => note(reason),
            }
        }
    };
    eprintln!("checking {}", number_name(old.number));
    let (before, general_before) = score(old.adapter.as_deref())?;
    eprintln!("checking the new version");
    let (after, general_after) = score(Some(&trained))?;

    let changed = |from: &[Value], to: &[Value]| -> Vec<String> {
        from.iter()
            .zip(to)
            .zip(&tasks)
            .filter(|((f, t), _)| !exam::passed(f) && exam::passed(t))
            .map(|(_, task)| task.name.clone())
            .collect()
    };
    let passed = |r: &[Value]| r.iter().filter(|r| exam::passed(r)).count();
    let (newly_fixed, newly_broken) = (changed(&before, &after), changed(&after, &before));
    let (old_passed, new_passed) = (passed(&before), passed(&after));
    let luck = luck(newly_fixed.len(), newly_broken.len());
    let verdict = verdict(old_passed, new_passed, luck);

    let right = |r: &[bool]| r.iter().filter(|r| **r).count();
    let lost: Vec<String> = questions
        .iter()
        .zip(general_before.iter().zip(&general_after))
        .filter(|(_, (old, new))| **old && !**new)
        .map(|(q, _)| q.question.clone())
        .collect();
    let (old_right, new_right) = (right(&general_before), right(&general_after));
    let gained = new_right + lost.len() - old_right;
    let general = General {
        old_right,
        new_right,
        total: questions.len(),
        damaged: damaged(
            lost.len(),
            gained,
            questions.len(),
            self::luck(lost.len(), gained),
        ),
        lost,
    };

    let mut db = Workers::open(home)?;
    let about = format!("night, {learned_from} corrections, {verdict}");
    let new_version = db.add(&a.worker, &trained, &about)?;
    if verdict == "worse" {
        db.reject(&a.worker, new_version)?;
    }
    let report = Report {
        worker: a.worker.clone(),
        job: job.id()?,
        started,
        ended: seconds()?,
        device,
        learned_from,
        corrections_not_allowed: not_allowed,
        tasks_left_out: count - tasks.len(),
        pauses,
        old_version: old.number,
        new_version,
        old_passed,
        new_passed,
        total: tasks.len(),
        newly_fixed,
        newly_broken,
        luck,
        verdict: verdict.into(),
        general: Some(general),
    };
    let reports = folder.join("reports");
    fs::create_dir_all(&reports)?;
    // Named by version, so the newest report is the one with the highest number.
    let partial = reports.join("new.partial");
    fs::write(&partial, serde_json::to_vec_pretty(&report)?)?;
    fs::rename(&partial, reports.join(format!("{new_version}.json")))?;
    // The version and report are safe, so the working files can go.
    fs::remove_dir_all(&work)?;
    show(home, &a.worker, as_json)
}

fn newest(home: &Path, worker: &str) -> Result<Option<(Version, Report)>> {
    for v in Workers::open(home)?.versions(worker)?.into_iter().rev() {
        let p = home.join(format!("workers/{worker}/reports/{}.json", v.number));
        if p.exists() {
            return Ok(Some((v, serde_json::from_slice(&fs::read(p)?)?)));
        }
    }
    Ok(None)
}

/// All reports that are left, the newest first.
pub fn all(home: &Path, worker: &str) -> Result<Vec<Value>> {
    let mut all = Vec::new();
    // Asks the database first, so that only the name of a worker becomes a path.
    for v in Workers::open(home)?.versions(worker)?.into_iter().rev() {
        let p = home.join(format!("workers/{worker}/reports/{}.json", v.number));
        if p.exists() {
            all.push(serde_json::to_value(serde_json::from_slice::<Report>(
                &fs::read(p)?,
            )?)?);
        }
    }
    Ok(all)
}

/// The newest report, for the window.
pub fn latest(home: &Path, worker: &str) -> Result<Option<Value>> {
    let report = newest(home, worker)?;
    Ok(report.map(|(_, r)| serde_json::to_value(r)).transpose()?)
}

pub fn show(home: &Path, worker: &str, as_json: bool) -> Result<()> {
    let (version, r) =
        newest(home, worker)?.with_context(|| format!("{worker} has no report yet"))?;
    if as_json {
        println!("{}", serde_json::to_string(&r)?);
        return Ok(());
    }
    let n = r.new_version;
    println!("Morning report for {worker}\n");
    println!(
        "Learned from {} corrections in {} minutes on {}",
        r.learned_from,
        (r.ended - r.started).div_ceil(60),
        r.device
    );
    if r.corrections_not_allowed > 0 {
        println!(
            "{} corrections were not used: training is not allowed for them",
            r.corrections_not_allowed
        );
    }
    if r.tasks_left_out > 0 {
        println!(
            "{} tasks were left out because the corrections contain them",
            r.tasks_left_out
        );
    }
    if !r.pauses.is_empty() {
        println!("Paused {} times: {}", r.pauses.len(), r.pauses.join("; "));
    }
    println!();
    println!(
        "{:<20} {}/{}",
        number_name(r.old_version),
        r.old_passed,
        r.total
    );
    println!("{:<20} {}/{}\n", number_name(n), r.new_passed, r.total);
    for (label, names) in [
        ("Newly fixed", &r.newly_fixed),
        ("Newly broken", &r.newly_broken),
    ] {
        if !names.is_empty() {
            println!("{label}: {}", names.join(", "));
        }
    }
    println!(
        "{}",
        match r.verdict.as_str() {
            "better" => "Result: better, and unlikely to be luck",
            "worse" => "Result: worse. The new version was rejected and nothing changed",
            _ => "Result: not proven. The difference could be luck",
        }
    );
    if let Some(g) = &r.general {
        println!(
            "\nGeneral questions: {} of {} right before, {} now",
            g.old_right, g.total, g.new_right
        );
        if g.damaged {
            println!("Warning: this training made other answers worse. For example:");
            for q in g.lost.iter().take(3) {
                println!("  {}", q.trim_end_matches(" Reply with only the answer."));
            }
        }
    }
    if version.active {
        println!("You are using version {n}. To go back: langrad undo {worker}");
    } else if !version.rejected {
        println!("\nYou decide. Until then, {worker} stays as it was.");
        println!("  use it      langrad keep {worker} {n}");
        println!("  refuse it   langrad reject {worker} {n}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luck_matches_known_values() {
        // The learning test's first two results, computed separately.
        assert!((luck(17, 6) - 0.017345).abs() < 1e-6);
        assert!((luck(17, 2) - 0.000364).abs() < 1e-6);
        assert_eq!(luck(0, 0), 1.0);
        assert_eq!(luck(0, 5), 1.0);
    }

    #[test]
    fn small_gains_are_not_called_better() {
        assert_eq!(verdict(30, 41, luck(17, 6)), "better");
        assert_eq!(verdict(30, 32, luck(2, 0)), "not proven");
        assert_eq!(verdict(30, 30, 1.0), "not proven");
        assert_eq!(verdict(30, 29, luck(0, 1)), "worse");
    }

    #[test]
    fn tasks_seen_in_training_are_left_out() {
        let task = |name: &str| Task {
            name: name.into(),
            buggy: format!("fn {name}() {{ 1 }}\n"),
            fixed: format!("fn {name}() {{ 2 }}\n"),
            tests: String::new(),
        };
        let pairs = [("Fix fn a() {\n  1 }".to_string(), "x".to_string())];
        let left = unseen(vec![task("a"), task("b")], &pairs);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, "b");
    }
}

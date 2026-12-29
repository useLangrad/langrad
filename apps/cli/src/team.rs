//! `team` lets several workers repair a project together, and compares them
//! with one worker. What comes out is a proposed change, used only after the
//! user says yes with `changes apply`.
//!
//! Exit codes: 0 a repair is proposed, or nothing needs one; 1 an error;
//! 2 wrong options; 3 no repair found; 4 a repair is proposed, but tests still
//! fail; 5 stopped, can be continued; 6 the comparison ended and the team did
//! not pass.

use crate::{coding, workers};
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use code::{change::Changes, project::plain};
use engine::{Chat, Device, SamplerConfig, Tokenizer, store::Store as ModelStore};
use learn::versions::Workers;
use policy::Gate;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use teams::{
    Budget, Output, Role,
    compare::{self, About, Attempt, Report, Tasks, Who},
    run::{Engine, Team, Worker},
    store::{NewRun, Privacy, State, Store},
    work::{ALLOWED, AddOn, Ask, Crew, Done, Reply, USUAL_GOAL, Workshop, usual_plan},
};

/// Set by the window that starts this program: it ends when its input closes.
pub const UNTIL_CLOSED: &str = "LANGRAD_UNTIL_CLOSED";
const NO_REPAIR: i32 = 3;
const PARTLY: i32 = 4;
const STOPPED: i32 = 5;
const NOT_PASSED: i32 = 6;
const CONTEXT: usize = 4096;
/// A stopped run can be continued for a week.
const KEEP: i64 = 7 * 24 * 3600;

#[derive(Subcommand)]
pub enum Command {
    /// Repair a project with a team, or with one worker where the team has
    /// not proven better
    Run(RunArgs),
    /// Show the last runs, or everything about one
    Status { run: Option<String> },
    /// Stop a run, or all of them, after the step it is working on
    Stop {
        run: Option<String>,
        /// End it for good; it cannot be continued
        #[arg(long)]
        end: bool,
    },
    /// Continue a run that was stopped
    Resume {
        run: String,
        /// auto, cpu or gpu
        #[arg(long, default_value = "auto")]
        device: Device,
    },
    /// Measure whether the team repairs more than one worker with the same
    /// time, tokens and tool calls. The same command continues it.
    Compare(CompareArgs),
}

/// All of them must be made from the same model.
#[derive(Args, Clone, Serialize, Deserialize)]
pub struct Names {
    /// The worker that leads, and works alone where there is no team
    worker: String,
    /// Another worker that also proposes repairs; can be given several times
    #[arg(long = "with")]
    #[serde(default)]
    with: Vec<String>,
    /// Worker trained to find the place of a mistake
    #[arg(long)]
    research: Option<String>,
    /// Worker trained to judge whether a change is safe
    #[arg(long)]
    security: Option<String>,
}

#[derive(Args)]
pub struct RunArgs {
    #[command(flatten)]
    names: Names,
    /// The Rust project to repair. It is copied; nothing in it is changed.
    #[arg(long)]
    workspace: PathBuf,
    /// What to do; functions you name are tried first
    #[arg(long, default_value = USUAL_GOAL)]
    goal: String,
    /// Use the team even if it has not proven better
    #[arg(long, conflicts_with = "alone")]
    team: bool,
    /// Use one worker even if the team has proven better
    #[arg(long)]
    alone: bool,
    /// Stop after this many minutes
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u64).range(1..=1440))]
    minutes: u64,
    /// Stop after this many tokens, read and written
    #[arg(long, default_value_t = 20_000, value_parser = clap::value_parser!(u64).range(500..=10_000_000))]
    tokens: u64,
    /// Stop after this many copies, test runs and questions to the model
    #[arg(long, default_value_t = 80, value_parser = clap::value_parser!(u32).range(10..=10_000))]
    tool_calls: u32,
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    device: Device,
}

#[derive(Args)]
pub struct CompareArgs {
    #[command(flatten)]
    names: Names,
    #[arg(long, default_value = "fixtures/learning/team.jsonl")]
    tasks: PathBuf,
    /// Where to write the result; by default where `team run` looks for it
    #[arg(long)]
    out: Option<PathBuf>,
    /// Only say how much work it is
    #[arg(long)]
    count: bool,
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    device: Device,
}

/// The one model that is loaded, with the add-on it was loaded with.
struct Models {
    folder: PathBuf,
    device: Device,
    tokenizer: Tokenizer,
    loaded: Option<(Option<PathBuf>, Chat)>,
}

impl Models {
    fn new(store: &ModelStore, model: &str, device: Device) -> Result<Self> {
        let folder = store.path(model)?;
        Ok(Self {
            tokenizer: Tokenizer::load(&folder.join("tokenizer.json"))?,
            folder,
            device,
            loaded: None,
        })
    }

    fn chat(&mut self, add_on: Option<&Path>) -> Result<&mut Chat> {
        let fits = |l: &(Option<PathBuf>, Chat)| l.0.as_deref() == add_on;
        if !self.loaded.as_ref().is_some_and(fits) {
            // The old one is gone from memory before the next one comes.
            self.loaded = None;
            let chat = Chat::load(&self.folder, self.device, CONTEXT, add_on)?;
            self.loaded = Some((add_on.map(Path::to_path_buf), chat));
        }
        Ok(&mut self.loaded.as_mut().context("no model is loaded")?.1)
    }
}

impl Ask for Models {
    fn size(&mut self, question: &str) -> Result<u64> {
        let all =
            engine::chat::conversation_tokens(&self.tokenizer, "", &[], question, usize::MAX)?;
        Ok(all.0.len() as u64)
    }

    fn ask(
        &mut self,
        question: &str,
        add_on: Option<&Path>,
        most: u64,
        attempt: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<Reply> {
        let room = (CONTEXT as u64).saturating_sub(self.size(question)?);
        if room < 100 {
            // A function this long cannot be repaired; others can.
            return Ok(Reply {
                text: String::new(),
                tokens: 0,
            });
        }
        let sampling = SamplerConfig {
            temperature: if attempt == 0 { 0.0 } else { 0.7 },
            top_p: 0.8,
            top_k: 20,
            seed: attempt as u64,
        };
        let most = usize::try_from(most.min(room))?;
        let answer = self.chat(add_on)?.ask(question, most, sampling, |_| {
            if stop() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })?;
        Ok(Reply {
            text: answer.text,
            tokens: (answer.prompt_tokens + answer.output_tokens) as u64,
        })
    }
}

fn crew(home: &Path, names: &Names) -> Result<Crew> {
    let versions = Workers::open(home)?;
    let one = |worker: &str| -> Result<(String, AddOn)> {
        let active = workers::active(home, worker)?;
        let all = versions.versions(worker)?;
        let sha256 = all.iter().find(|v| v.number == active.number);
        let add_on = AddOn {
            name: format!("{worker} ({})", workers::number_name(active.number)),
            sha256: sha256.map(|v| v.sha256.clone()).unwrap_or_default(),
            file: active.adapter,
        };
        Ok((active.model, add_on))
    };
    let (model, lead) = one(&names.worker)?;
    let same = |worker: &str| -> Result<AddOn> {
        let (other, add_on) = one(worker)?;
        ensure!(
            other == model,
            "{worker} is made from {other}, but {} from {model}; a team shares one model",
            names.worker
        );
        Ok(add_on)
    };
    let mut developers = vec![lead];
    for w in &names.with {
        let next = same(w)?;
        ensure!(
            developers.iter().all(|d| d.sha256 != next.sha256),
            "{w} learned the same as another worker of this team; leave it out"
        );
        developers.push(next);
    }
    Ok(Crew {
        developers,
        research: names.research.as_deref().map(same).transpose()?,
        security: names.security.as_deref().map(same).transpose()?,
        model,
    })
}

/// One team or comparison at a time: each loads a model.
fn only_one(home: &Path) -> Result<fs::File> {
    let lock = fs::File::create(home.join("team.lock"))?;
    ensure!(
        lock.try_lock().is_ok(),
        "another team or comparison is working on this computer; wait for it or stop it first"
    );
    Ok(lock)
}

fn clock() -> i64 {
    // A broken clock ends every deadline instead of none.
    learn::now().unwrap_or(i64::MAX)
}

fn minus(a: Budget, b: Budget) -> Budget {
    Budget {
        seconds: a.seconds.saturating_sub(b.seconds),
        tokens: a.tokens.saturating_sub(b.tokens),
        tool_calls: a.tool_calls.saturating_sub(b.tool_calls),
    }
}

/// Work on a run until it ends or is stopped.
fn drive(home: &Path, runs: &Store, id: &str, crew: &Crew, shop: &Workshop) -> Result<State> {
    let run = runs.run(id)?;
    let team = Team {
        workers: crew
            .members()
            .into_iter()
            .map(|member| Worker { member, does: shop })
            .collect(),
        checker: shop,
        hands: None,
    };
    let gate = Gate::open(home, &format!("team run {id}"))?;
    let engine = Engine {
        store: runs,
        gate: &gate,
        team: &team,
        clock: &clock,
    };
    if !run.state.is_final() && runs.steps(id)?.is_empty() {
        if run.goal.trim() == USUAL_GOAL {
            let left = minus(run.budget, runs.used(id)?);
            engine.accept(id, &usual_plan(crew, left))??;
        } else {
            engine.plan(id, shop)?;
        }
    }
    engine.run(id)
}

/// Also ends the telling if the work crashes.
struct Ended<'a>(&'a AtomicBool);

impl Drop for Ended<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Tell what happens in a run while another thread works on it.
fn follow(home: &Path, id: &str, ended: &AtomicBool) -> Result<()> {
    let runs = Store::open(home)?;
    let mut last = runs.events(id, 0)?.last().map_or(0, |e| e.id);
    loop {
        let end = ended.load(Ordering::Relaxed);
        for e in runs.events(id, last)? {
            last = e.id;
            if let Some(step) = e.step {
                let note = e.note.lines().next().unwrap_or_default();
                eprintln!("{}: {} {}", plain(&step), e.what, plain(note));
            }
        }
        if end {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The change of an earlier try to finish the same run.
fn proposed_before(changes: &Changes, id: &str) -> Option<u32> {
    // A change that cannot be read must not keep a new one from being saved.
    let all = changes.list().ok()?;
    let mine = |c: &code::change::Change| c.steps.iter().any(|s| s["team_run"] == json!(id));
    all.iter().find(|c| mine(c)).map(|c| c.id)
}

/// Save the change if there is one, tell the result, and give the exit code.
fn result(home: &Path, done: Done, mut about: Value, as_json: bool) -> Result<i32> {
    let changes = Changes::open(home)?;
    let before = about["run"]
        .as_str()
        .and_then(|id| proposed_before(&changes, id));
    let change = match (before, done.change) {
        (Some(id), _) => Some(changes.get(id)?),
        (None, Some(c)) => Some(changes.propose(c)?),
        (None, None) => None,
    };
    let (word, code) = match &change {
        Some(c) if c.remaining.is_empty() => ("proposed", 0),
        Some(_) => ("partly", PARTLY),
        None if done.nothing_failed => ("nothing_fails", 0),
        None => ("gave_up", NO_REPAIR),
    };
    if as_json {
        about["result"] = json!(word);
        about["why"] = json!(done.end);
        about["used"] = json!(done.used);
        about["answers"] = json!(done.answers);
        if let Some(c) = &change {
            about["change"] = serde_json::to_value(c)?;
            about["approval"] = json!(c.approval());
            about["diff"] = json!(c.diff());
            about["doubts"] = json!(c.doubts());
        }
        println!("{about}");
        return Ok(code);
    }
    match change {
        Some(c) => coding::changes(home, coding::Command::Show { id: c.id }, false)?,
        None if done.nothing_failed => {
            println!("all tests already pass; there is nothing to repair");
        }
        None => println!(
            "no repair found: {}. The project was not changed",
            plain(&done.end)
        ),
    }
    Ok(code)
}

/// Which of the two works, and why.
fn choose(home: &Path, crew: &Crew, args: &RunArgs) -> (bool, String) {
    if args.team {
        return (true, "you chose the team".into());
    }
    if args.alone {
        return (false, "you chose one worker".into());
    }
    if args.goal.trim() != USUAL_GOAL {
        return (
            false,
            format!("the team was only compared on the goal \"{USUAL_GOAL}\""),
        );
    }
    compare::team_is_default(home, &crew.id())
}

fn names_file(home: &Path, id: &str) -> PathBuf {
    home.join("team-runs").join(format!("{id}.json"))
}

fn begin(home: &Path, store: &ModelStore, args: &RunArgs, as_json: bool) -> Result<i32> {
    let mut crew = crew(home, &args.names)?;
    let workspace = args
        .workspace
        .canonicalize()
        .with_context(|| format!("opening {}", args.workspace.display()))?;
    let _lock = only_one(home)?;
    let (team, why) = choose(home, &crew, args);
    let who = if team { "a team" } else { "one worker" };
    eprintln!("working with {who}: {}", plain(&why));
    let budget = Budget {
        seconds: args.minutes * 60,
        tokens: args.tokens,
        tool_calls: args.tool_calls,
    };
    if !team {
        crew.developers.truncate(1);
        let mut models = Models::new(store, &crew.model, args.device)?;
        let gate = Gate::open(home, &format!("{}: {}", args.names.worker, args.goal))?;
        let shop = Workshop::open(
            gate,
            &mut models,
            crew,
            &workspace,
            &args.goal,
            budget,
            vec![],
        )?;
        let end = shop.alone(&|| false, &mut |line| eprintln!("{}", plain(line)))?;
        let about = json!({"mode": "one_worker", "why_mode": why});
        return result(home, shop.done(&end), about, as_json);
    }
    let now = learn::now()?;
    let runs = Store::open(home)?;
    let run = runs.start(
        &NewRun {
            goal: args.goal.clone(),
            actor: "you".into(),
            workspace: workspace
                .to_str()
                .context("the path of the project is not UTF-8")?
                .into(),
            privacy: Privacy::LocalOnly,
            allowed: ALLOWED.to_vec(),
            budget,
            deadline: now + KEEP,
            at_once: 1,
        },
        now,
    )?;
    let file = names_file(home, &run.id);
    fs::create_dir_all(home.join("team-runs"))?;
    fs::write(&file, serde_json::to_vec(&args.names)?)?;
    eprintln!("run {}", run.id);
    let mut models = Models::new(store, &crew.model, args.device)?;
    work_on(home, &mut models, &runs, &run.id, &crew, &why, as_json)
}

fn work_on(
    home: &Path,
    models: &mut (dyn Ask + Send),
    runs: &Store,
    id: &str,
    crew: &Crew,
    why: &str,
    as_json: bool,
) -> Result<i32> {
    let run = runs.run(id)?;
    let steps = runs.steps(id)?;
    let saved: Vec<Output> = steps
        .iter()
        .filter(|s| s.role == Role::Developer && s.state == State::Completed)
        .map(|s| Output {
            step: s.id.clone(),
            text: s.output.clone().unwrap_or_default(),
            used: s.used,
        })
        .collect();
    let mut limit = minus(run.budget, runs.used(id)?);
    if run.state.is_final() {
        // Only the checked repair is tested once more, to propose it.
        limit.seconds = limit.seconds.max(600);
        limit.tool_calls = limit.tool_calls.max(10);
    }
    let gate = Gate::open(home, &format!("team: {}", run.goal))?;
    let workspace = Path::new(&run.workspace);
    let shop = Workshop::open(
        gate,
        models,
        crew.clone(),
        workspace,
        &run.goal,
        limit,
        saved,
    )?;
    let ended = AtomicBool::new(false);
    let state = std::thread::scope(|s| {
        s.spawn(|| follow(home, id, &ended));
        let _end = Ended(&ended);
        drive(home, runs, id, crew, &shop)
    })?;
    let about = json!({"mode": "team", "why_mode": why, "run": id});
    if !state.is_final() || state == State::Cancelled {
        let on = !state.is_final();
        if as_json {
            let word = if on { "stopped" } else { "ended" };
            println!("{}", json!({"result": word, "run": id}));
        } else if on {
            println!("stopped; to continue: langrad team resume {id}");
        } else {
            println!("the run was ended; nothing was changed");
        }
        return Ok(STOPPED);
    }
    if state == State::Completed && shop.done("").change.is_none() {
        shop.restore(&|| false)?;
    }
    shop.note(json!({"step": "team", "team_run": id, "steps": runs.steps(id)?.len()}));
    let failed = runs.steps(id)?.into_iter().find_map(|s| s.complaint);
    let end = match (state, failed) {
        (State::Completed, _) => "every test passes".to_string(),
        (State::TimedOut, _) => "the time limit was reached".into(),
        (_, why) => why.unwrap_or_else(|| "a step failed".into()),
    };
    result(home, shop.done(&end), about, as_json)
}

fn resume(home: &Path, store: &ModelStore, id: &str, device: Device, json: bool) -> Result<i32> {
    let runs = Store::open(home)?;
    let run = runs.run(id)?;
    ensure!(
        !run.state.is_final() || run.state == State::Completed,
        "this run is over; start a new one with `langrad team run`"
    );
    let file = names_file(home, &run.id);
    let names = fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
    let crew = crew(home, &serde_json::from_slice(&names)?)?;
    let _lock = only_one(home)?;
    if !run.state.is_final() {
        runs.resume(id, learn::now()?)?;
    }
    let why = "it began as a team";
    let mut models = Models::new(store, &crew.model, device)?;
    work_on(home, &mut models, &runs, id, &crew, why, json)
}

fn status(home: &Path, id: Option<&str>, as_json: bool) -> Result<()> {
    let runs = Store::open(home)?;
    let word = |v: &State| -> Result<String> {
        Ok(serde_json::to_value(v)?
            .as_str()
            .unwrap_or_default()
            .replace('_', " "))
    };
    let Some(id) = id else {
        let all = runs.runs(20)?;
        if as_json {
            println!("{}", serde_json::to_string(&all)?);
        } else if all.is_empty() {
            println!("no team has worked yet");
        } else {
            for r in all {
                let stopped = if r.paused { " (stopped)" } else { "" };
                let (goal, place) = (plain(&r.goal), plain(&r.workspace));
                println!("{}\t{}{stopped}\t{goal}\t{place}", r.id, word(&r.state)?);
            }
        }
        return Ok(());
    };
    let (run, steps, used) = (runs.run(id)?, runs.steps(id)?, runs.used(id)?);
    if as_json {
        let events = runs.events(id, 0)?;
        println!(
            "{}",
            json!({"run": run, "steps": steps, "used": used, "events": events})
        );
        return Ok(());
    }
    let stopped = if run.paused { " (stopped)" } else { "" };
    println!("{}{stopped}: {}", word(&run.state)?, plain(&run.goal));
    println!(
        "used {} of {} seconds, {} of {} tokens",
        used.seconds, run.budget.seconds, used.tokens, run.budget.tokens
    );
    for s in steps {
        println!(
            "  {:<10} {:<20} attempt {} of {}  {}",
            plain(&s.id),
            word(&s.state)?,
            s.attempt,
            s.most_attempts,
            plain(&s.goal)
        );
        if let Some(why) = s.complaint {
            println!(
                "             {}",
                plain(why.lines().next().unwrap_or_default())
            );
        }
    }
    Ok(())
}

fn stop(home: &Path, id: Option<&str>, end: bool, as_json: bool) -> Result<()> {
    let (runs, now) = (Store::open(home)?, learn::now()?);
    let open: Vec<String> = match id {
        Some(id) => vec![runs.run(id)?.id],
        None => runs
            .runs(u32::MAX)?
            .into_iter()
            .filter(|r| !r.state.is_final())
            .map(|r| r.id)
            .collect(),
    };
    for id in &open {
        if end {
            runs.stop(id, now)?;
        } else {
            runs.pause(id, now)?;
        }
    }
    if as_json {
        println!("{}", json!({"stopped": open, "ended": end}));
    } else if open.is_empty() {
        println!("no team is working");
    } else {
        for id in open {
            if end {
                println!("run {id} is ended");
            } else {
                println!("run {id} stops after its present step");
                println!("to continue: langrad team resume {id}");
            }
        }
    }
    Ok(())
}

/// One side of the comparison on one task.
fn solve(
    record: &Path,
    models: &mut (dyn Ask + Send),
    crew: &Crew,
    who: Who,
    task: &eval::Task,
) -> Result<Attempt> {
    let project = record.join("project");
    if project.exists() {
        fs::remove_dir_all(&project)?;
    }
    compare::write_project(task, &project)?;
    let project = project.canonicalize()?;
    let gate = Gate::open(record, &format!("{who:?}: {}", task.name))?;
    let budget = compare::BUDGET;
    let mut crew = crew.clone();
    if who == Who::OneWorker {
        crew.developers.truncate(1);
    }
    let shop = Workshop::open(
        gate,
        models,
        crew.clone(),
        &project,
        USUAL_GOAL,
        budget,
        vec![],
    )?;
    let end = match who {
        Who::OneWorker => shop.alone(&|| false, &mut |_| {})?,
        Who::Team => {
            let (runs, now) = (Store::open(record)?, learn::now()?);
            let run = runs.start(
                &NewRun {
                    goal: USUAL_GOAL.into(),
                    actor: "comparison".into(),
                    workspace: task.name.clone(),
                    privacy: Privacy::LocalOnly,
                    allowed: ALLOWED.to_vec(),
                    budget,
                    deadline: now + i64::try_from(budget.seconds)?,
                    at_once: 1,
                },
                now,
            )?;
            match drive(record, &runs, &run.id, &crew, &shop)? {
                State::Completed => "every test passes".into(),
                State::TimedOut => "the time limit was reached".into(),
                _ => runs
                    .steps(&run.id)?
                    .into_iter()
                    .find_map(|s| s.complaint)
                    .unwrap_or_else(|| "a step failed".into()),
            }
        }
    };
    let done = shop.done(&end);
    Ok(Attempt {
        code: done.change.as_ref().and_then(compare::code_of),
        end: done.end,
        used: done.used,
        answers: done.answers,
    })
}

fn told(report: &Report) -> String {
    match &report.result {
        None => format!(
            "{} of {} tasks are done; the same command continues",
            report.rows.len(),
            report.about.tasks
        ),
        Some(j) => format!(
            "{}\none worker {} of {}, team {} of {} (only the team {}, only one worker {})\n\
             gain {:.1} points, 95% interval {:.1} to {:.1}\n{}",
            if j.passed {
                "passed: the team becomes the default for these workers"
            } else {
                "not passed: one worker stays the default"
            },
            j.one_worker,
            j.tasks,
            j.team,
            j.tasks,
            j.only_team,
            j.only_one_worker,
            j.gain * 100.0,
            j.low * 100.0,
            j.high * 100.0,
            j.why
        ),
    }
}

fn comparison(home: &Path, store: &ModelStore, a: &CompareArgs, as_json: bool) -> Result<i32> {
    let tasks = Tasks::read(&a.tasks)?;
    let decides = tasks.sha256 == compare::TASKS;
    if a.count {
        let most = compare::BUDGET.tool_calls;
        let n = tasks.list.len();
        if as_json {
            println!(
                "{}",
                json!({"tasks": n, "decides": decides, "budget": compare::BUDGET})
            );
        } else {
            println!(
                "{n} tasks, each done twice, with at most {} seconds, {} tokens and {most} tool calls each time",
                compare::BUDGET.seconds,
                compare::BUDGET.tokens
            );
        }
        return Ok(0);
    }
    let crew = crew(home, &a.names)?;
    ensure!(
        crew.developers.len() > 1 || crew.research.is_some() || crew.security.is_some(),
        "this team has only one worker; add others with --with, --research or --security"
    );
    if !decides {
        eprintln!("these are not the tasks fixed for the decision; the result is only exploratory");
    }
    let _lock = only_one(home)?;
    let mut models = Models::new(store, &crew.model, a.device)?;
    // Also shows, before anything counts, that every add-on can be used.
    let mut device = String::new();
    let all = crew.developers.iter();
    for add_on in all.chain(&crew.research).chain(&crew.security) {
        device = models.chat(add_on.file.as_deref())?.device();
    }
    let runner = eval::Runner::new()?;
    let id = crew.id();
    let members = [
        ("developer", crew.developers.iter().collect::<Vec<_>>()),
        ("research", crew.research.iter().collect()),
        ("security", crew.security.iter().collect()),
    ];
    let members = members
        .iter()
        .flat_map(|(role, all)| all.iter().map(move |a| (role, a)))
        .map(|(role, a)| format!("{role}: {} {}", a.name, a.sha256));
    let members = std::iter::once(format!("model: {}", crew.model))
        .chain(members)
        .collect();
    let about = About::new(&id, members, &tasks, &device);
    let place = compare::place(home, &id);
    let file = match (&a.out, decides) {
        (Some(out), _) => out.clone(),
        (None, true) => place,
        (None, false) => bail!("give --out for a comparison with other tasks"),
    };
    let record = home.join("team-tests/record");
    fs::create_dir_all(&record)?;
    let report = compare::run(
        &file,
        about,
        &tasks,
        &clock,
        &|| false,
        &mut |who, task| {
            // Both sides pay for loading the model.
            models.loaded = None;
            solve(&record, &mut models, &crew, who, task)
        },
        &|code, tests| runner.score(code, tests),
        &mut |line| eprintln!("{line}"),
    )?;
    if as_json {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        println!("{}\nsaved in {}", told(&report), file.display());
    }
    Ok(match report.result {
        Some(j) if j.passed => 0,
        Some(_) => NOT_PASSED,
        None => STOPPED,
    })
}

/// Ends the program itself where the result has an exit code of its own.
pub fn run(home: &Path, store: &ModelStore, command: Command, as_json: bool) -> Result<()> {
    if std::env::var_os(UNTIL_CLOSED).is_some() {
        std::thread::spawn(|| {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            std::process::exit(STOPPED);
        });
    }
    let code = match command {
        Command::Run(args) => begin(home, store, &args, as_json)?,
        Command::Status { run } => {
            status(home, run.as_deref(), as_json)?;
            0
        }
        Command::Stop { run, end } => {
            stop(home, run.as_deref(), end, as_json)?;
            0
        }
        Command::Resume { run, device } => resume(home, store, &run, device, as_json)?,
        Command::Compare(args) => comparison(home, store, &args, as_json)?,
    };
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Line {
        #[command(subcommand)]
        command: Command,
    }

    #[test]
    fn options_combine_as_documented() {
        let ok = |line: &str| Line::try_parse_from(line.split(' ')).is_ok();
        assert!(ok(
            "t run dev --workspace . --with b --with c --security s --team"
        ));
        assert!(ok(
            "t run dev --workspace . --alone --minutes 5 --tokens 900"
        ));
        assert!(!ok("t run dev --workspace . --alone --team"));
        assert!(!ok("t run dev"));
        assert!(!ok("t run dev --workspace . --minutes 0"));
        assert!(!ok("t run dev --workspace . --tokens 0"));
        assert!(!ok("t run dev --workspace . --tool-calls 9"));
        assert!(ok("t status") && ok("t status 12") && ok("t stop --end"));
        assert!(ok("t resume 12 --device cpu") && !ok("t resume"));
        assert!(ok("t compare dev --with b --tasks x --out y --count"));
    }

    #[cfg(target_os = "macos")]
    mod with_a_project {
        use super::*;
        use std::sync::atomic::AtomicU32;

        struct Folder(PathBuf);
        impl Folder {
            fn new() -> Self {
                static N: AtomicU32 = AtomicU32::new(0);
                let name = format!(
                    "langrad-team-cli-{}-{}",
                    std::process::id(),
                    N.fetch_add(1, Ordering::Relaxed)
                );
                let root = std::env::temp_dir().canonicalize().unwrap().join(name);
                fs::create_dir_all(&root).unwrap();
                Self(root)
            }
        }
        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        /// Test data: the add-on named here knows the answer.
        struct Knows(&'static str, u32);
        const ANSWER: &str = "```rust\npub fn double(n: u32) -> u32 {\n    n * 2\n}\n```";

        impl Ask for Knows {
            fn size(&mut self, question: &str) -> Result<u64> {
                Ok(question.len() as u64 / 4)
            }
            fn ask(
                &mut self,
                _: &str,
                add_on: Option<&Path>,
                _: u64,
                _: usize,
                _: &dyn Fn() -> bool,
            ) -> Result<Reply> {
                self.1 += 1;
                let right = add_on.is_some_and(|a| a == Path::new(self.0));
                let text = if right {
                    ANSWER.into()
                } else {
                    ANSWER.replace("n * 2", "n + 3")
                };
                Ok(Reply { text, tokens: 200 })
            }
        }

        fn task(name: &str) -> eval::Task {
            eval::Task {
                name: name.into(),
                buggy: "pub fn double(n: u32) -> u32 {\n    n + 2\n}\n".into(),
                fixed: String::new(),
                tests: "#[test]\nfn visible() {\n    assert_eq!(double(5), 10);\n}\n\n#[test]\nfn hidden() {\n    assert_eq!(double(7), 14);\n}\n".into(),
            }
        }

        fn crew() -> Crew {
            let one = |name: &str| AddOn {
                name: name.into(),
                sha256: name.into(),
                file: Some(name.into()),
            };
            Crew {
                model: "test model".into(),
                developers: vec![one("a"), one("b")],
                research: None,
                security: None,
            }
        }

        #[test]
        fn a_comparison_runs_both_sides_for_real() {
            let home = Folder::new();
            let tasks = Tasks {
                list: vec![task("double-1"), task("double-2")],
                sha256: "test data".into(),
            };
            let runner = eval::Runner::new().unwrap();
            let mut ask = Knows("b", 0);
            let report = compare::run(
                &home.0.join("out/result.json"),
                About::new(&crew().id(), vec![], &tasks, "test device"),
                &tasks,
                &clock,
                &|| false,
                &mut |who, t| solve(&home.0, &mut ask, &crew(), who, t),
                &|code, tests| runner.score(code, tests),
                &mut |_| {},
            )
            .unwrap();
            for r in &report.rows {
                assert!(r.team.fixed, "{r:?}");
                assert!(
                    !r.one_worker.fixed && r.one_worker.end.contains("tokens"),
                    "{r:?}"
                );
                for s in [&r.team, &r.one_worker] {
                    assert!(s.used.tokens <= compare::BUDGET.tokens);
                    assert_eq!(s.used.tokens, u64::from(s.answers) * 200);
                }
                assert!(r.one_worker.answers > r.team.answers);
            }
            // Two tasks from one function prove nothing about others, but the
            // counts are there.
            let j = report.result.as_ref().unwrap();
            assert_eq!((j.one_worker, j.team, j.functions), (0, 2, 1));
            assert!(told(&report).contains("team 2 of 2"));
        }

        #[test]
        fn a_run_is_stopped_continued_and_proposes_one_change() {
            let home = Folder::new();
            let project = home.0.join("project");
            compare::write_project(&task("double-1"), &project).unwrap();
            let source = project.join("src/lib.rs");
            let original = fs::read_to_string(&source).unwrap();
            let runs = Store::open(&home.0).unwrap();
            let now = learn::now().unwrap();
            let id = runs
                .start(
                    &NewRun {
                        goal: USUAL_GOAL.into(),
                        actor: "you".into(),
                        workspace: project.to_str().unwrap().into(),
                        privacy: Privacy::LocalOnly,
                        allowed: ALLOWED.to_vec(),
                        budget: Budget {
                            seconds: 600,
                            tokens: 5000,
                            tool_calls: 40,
                        },
                        deadline: now + KEEP,
                        at_once: 1,
                    },
                    now,
                )
                .unwrap()
                .id;
            let mut ask = Knows("a", 0);
            let mut go = || work_on(&home.0, &mut ask, &runs, &id, &crew(), "test", true).unwrap();
            stop(&home.0, None, false, true).unwrap();
            assert_eq!(go(), STOPPED);
            let changes = Changes::open(&home.0).unwrap();
            assert!(changes.list().unwrap().is_empty());
            runs.resume(&id, now).unwrap();
            assert_eq!(go(), 0);
            // Again, as after a crash just before or after the change was saved
            assert_eq!(go(), 0);
            let all = changes.list().unwrap();
            assert_eq!(all.len(), 1);
            assert_eq!(fs::read_to_string(&source).unwrap(), original);
            status(&home.0, Some(&id), true).unwrap();
            assert!(changes.apply(all[0].id, "").is_err());
            changes.apply(all[0].id, &all[0].approval()).unwrap();
            assert!(fs::read_to_string(&source).unwrap().contains("n * 2"));
            assert_eq!(ask.1, 1);
        }

        #[test]
        fn one_worker_is_the_default_until_the_team_has_passed() {
            let home = Folder::new();
            let args = |line: &str| match Line::parse_from(line.split(' ')).command {
                Command::Run(a) => choose(&home.0, &crew(), &a),
                _ => unreachable!(),
            };
            let (team, why) = args("t run a --workspace .");
            assert!(!team && why.contains("no comparison"), "{why}");
            assert!(args("t run a --workspace . --team").0);
            let (team, why) = args("t run a --workspace . --goal other");
            assert!(!team && why.contains("only compared"), "{why}");
        }

        #[test]
        fn two_teams_at_once_are_refused() {
            let home = Folder::new();
            let first = only_one(&home.0).unwrap();
            assert!(only_one(&home.0).is_err());
            drop(first);
            only_one(&home.0).unwrap();
        }
    }
}

//! Does a team repair more than one worker with the same time, tokens and
//! tool calls? The rule was written down in docs/team-test.md before any
//! result; this file carries it out and decides which of the two is the
//! default.

use crate::Budget;
use anyhow::{Context, Result, bail, ensure};
use code::{change::Change, project::digest};
use eval::{Outcome, Task};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

/// Digest of the tasks the decision is made with.
pub const TASKS: &str = "ac1d7f421f2db24ffa17d7cee69ad09f429039d2c567d82440c6b4faaa019d10";
/// What each side may use for one task.
pub const BUDGET: Budget = Budget {
    seconds: 480,
    tokens: 3000,
    tool_calls: 40,
};
/// Smallest gain that is worth a team, as a share of all tasks.
pub const LEAST_GAIN: f64 = 0.03;
const DRAWS: usize = 20_000;
const FORMAT: u32 = 1;
const MOST_FILE: u64 = 20_000_000;

pub struct Tasks {
    pub list: Vec<Task>,
    pub sha256: String,
}

impl Tasks {
    pub fn read(file: &Path) -> Result<Self> {
        let text =
            fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        let list =
            eval::read_tasks(&text).with_context(|| format!("reading {}", file.display()))?;
        let names: BTreeSet<&str> = list.iter().map(|t| t.name.as_str()).collect();
        ensure!(names.len() == list.len(), "two tasks have the same name");
        Ok(Self {
            sha256: digest(text.as_bytes()),
            list,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    OneWorker,
    Team,
}

/// What one side did with one task, before it is scored.
pub struct Attempt {
    /// The corrected code, without tests
    pub code: Option<String>,
    /// Why it ended
    pub end: String,
    pub used: Budget,
    pub answers: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Side {
    /// All tests pass, also those it was never shown, and no limit was passed
    pub fixed: bool,
    pub end: String,
    pub used: Budget,
    pub answers: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub task: String,
    pub one_worker: Side,
    pub team: Side,
}

/// Everything that must be the same when a comparison continues.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct About {
    pub format: u32,
    /// Which workers, in which versions, working in which way
    pub crew: String,
    pub members: Vec<String>,
    pub tasks_sha256: String,
    pub tasks: usize,
    pub budget: Budget,
    pub device: String,
}

impl About {
    pub fn new(crew: &str, members: Vec<String>, tasks: &Tasks, device: &str) -> Self {
        Self {
            format: FORMAT,
            crew: crew.into(),
            members,
            tasks_sha256: tasks.sha256.clone(),
            tasks: tasks.list.len(),
            budget: BUDGET,
            device: device.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub about: About,
    pub started: i64,
    pub finished: Option<i64>,
    /// The task being worked on when this was written
    pub working_on: Option<String>,
    /// Tasks that were begun again after the program ended in the middle
    pub begun_again: BTreeMap<String, u32>,
    pub rows: Vec<Row>,
    pub result: Option<Judgement>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Judgement {
    pub tasks: usize,
    pub functions: usize,
    pub one_worker: usize,
    pub team: usize,
    pub only_one_worker: usize,
    pub only_team: usize,
    /// Gain of the team as a share of all tasks, and its 95% interval
    pub gain: f64,
    pub low: f64,
    pub high: f64,
    pub passed: bool,
    pub why: String,
}

/// Several mistakes were planted in one function, so its tasks belong together.
fn function(task: &str) -> &str {
    task.rsplit_once('-').map_or(task, |(name, _)| name)
}

/// A fixed sequence, so that the same rows always give the same interval.
struct Draws(u64);

impl Draws {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((u128::from(z ^ (z >> 31)) * n as u128) >> 64) as usize
    }
}

/// 95% interval of the gain: whole functions are drawn again at random, each
/// with both results of all its tasks.
fn interval(rows: &[Row]) -> (f64, f64) {
    let mut functions: BTreeMap<&str, (i64, i64)> = BTreeMap::new();
    for r in rows {
        let f = functions.entry(function(&r.task)).or_default();
        f.0 += i64::from(r.team.fixed) - i64::from(r.one_worker.fixed);
        f.1 += 1;
    }
    let functions: Vec<(i64, i64)> = functions.into_values().collect();
    let mut draws = Draws(1);
    let mut gains: Vec<f64> = (0..DRAWS)
        .map(|_| {
            let (mut gain, mut tasks) = (0, 0);
            for _ in 0..functions.len() {
                let f = functions[draws.below(functions.len())];
                gain += f.0;
                tasks += f.1;
            }
            gain as f64 / tasks as f64
        })
        .collect();
    gains.sort_by(f64::total_cmp);
    let cut = DRAWS / 40;
    (gains[cut - 1], gains[DRAWS - cut])
}

/// Apply the rule. `tasks` is how many there are, answered or not.
pub fn judge(rows: &[Row], tasks: usize) -> Judgement {
    let count = |f: &dyn Fn(&Row) -> bool| rows.iter().filter(|r| f(r)).count();
    let (one_worker, team) = (count(&|r| r.one_worker.fixed), count(&|r| r.team.fixed));
    let (low, high) = if rows.is_empty() {
        (0.0, 0.0)
    } else {
        interval(rows)
    };
    let gain = (team as f64 - one_worker as f64) / tasks.max(1) as f64;
    let why = if rows.len() < tasks || tasks == 0 {
        format!("only {} of {tasks} tasks are done", rows.len())
    } else if gain < LEAST_GAIN {
        format!(
            "the team repaired {team} of {tasks} and one worker {one_worker}; that is not {:.0} points more",
            LEAST_GAIN * 100.0
        )
    } else if low <= 0.0 {
        format!(
            "the team repaired {team} of {tasks} and one worker {one_worker}, which may be luck"
        )
    } else {
        String::new()
    };
    Judgement {
        tasks,
        functions: rows
            .iter()
            .map(|r| function(&r.task))
            .collect::<BTreeSet<_>>()
            .len(),
        one_worker,
        team,
        only_one_worker: count(&|r| r.one_worker.fixed && !r.team.fixed),
        only_team: count(&|r| r.team.fixed && !r.one_worker.fixed),
        gain,
        low,
        high,
        passed: why.is_empty(),
        why: if why.is_empty() {
            format!("the team repaired {team} of {tasks} and one worker {one_worker}")
        } else {
            why
        },
    }
}

fn save(file: &Path, report: &Report) -> Result<()> {
    let new = file.with_extension("new");
    let mut f = fs::File::create(&new).with_context(|| format!("writing {}", new.display()))?;
    f.write_all(&serde_json::to_vec_pretty(report)?)?;
    f.sync_all()?;
    fs::rename(&new, file).with_context(|| format!("writing {}", file.display()))
}

pub fn read(file: &Path) -> Result<Report> {
    let what = || format!("reading {}", file.display());
    let size = fs::metadata(file).with_context(what)?.len();
    ensure!(size <= MOST_FILE, "{} is too large", file.display());
    serde_json::from_slice(&fs::read(file)?).with_context(what)
}

/// One side may not pass because it used more than the other could.
fn scored(
    attempt: Result<Attempt>,
    task: &Task,
    score: &dyn Fn(&str, &str) -> Result<Outcome>,
) -> Result<Side> {
    let a = match attempt {
        Ok(a) => a,
        // An error is this side's failure and stays in the count.
        Err(e) => {
            return Ok(Side {
                fixed: false,
                end: format!("error: {e:#}"),
                used: Budget {
                    seconds: 0,
                    tokens: 0,
                    tool_calls: 0,
                },
                answers: 0,
            });
        }
    };
    let over = a.used.seconds > BUDGET.seconds
        || a.used.tokens > BUDGET.tokens
        || a.used.tool_calls > BUDGET.tool_calls;
    let outcome = match &a.code {
        Some(code) => Some(score(code, &task.tests)?),
        None => None,
    };
    let end = match outcome {
        _ if over => format!("used more than allowed; {}", a.end),
        Some(Outcome::Passed) | None => a.end,
        Some(o) => format!(
            "hidden tests: {}; {}",
            serde_json::to_value(o)?.as_str().unwrap_or_default(),
            a.end
        ),
    };
    Ok(Side {
        fixed: !over && outcome == Some(Outcome::Passed),
        end,
        used: a.used,
        answers: a.answers,
    })
}

/// Run the comparison, or continue the one in `file`. A task that was stopped
/// in the middle is begun again; a task that is done stays as it is.
#[allow(clippy::too_many_arguments)]
pub fn run(
    file: &Path,
    about: About,
    tasks: &Tasks,
    now: &dyn Fn() -> i64,
    stop: &dyn Fn() -> bool,
    solve: &mut dyn FnMut(Who, &Task) -> Result<Attempt>,
    score: &dyn Fn(&str, &str) -> Result<Outcome>,
    say: &mut dyn FnMut(&str),
) -> Result<Report> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let lock = fs::File::create(file.with_extension("lock"))?;
    ensure!(
        lock.try_lock().is_ok(),
        "this comparison is already running; wait for it or stop it first"
    );
    let mut report = if file.exists() {
        let old = read(file)?;
        ensure!(
            old.about == about,
            "{} belongs to other workers, tasks, limits or another computer; give a new file with --out",
            file.display()
        );
        old
    } else {
        Report {
            about,
            started: now(),
            finished: None,
            working_on: None,
            begun_again: BTreeMap::new(),
            rows: Vec::new(),
            result: None,
        }
    };
    let in_order = |r: &Report| {
        r.rows.len() <= tasks.list.len()
            && r.rows
                .iter()
                .zip(&tasks.list)
                .all(|(r, t)| r.task == t.name)
    };
    ensure!(
        in_order(&report),
        "{} does not fit the tasks; it was changed by hand",
        file.display()
    );
    if report.finished.is_some() {
        return Ok(report);
    }
    if let Some(task) = report.working_on.take() {
        *report.begun_again.entry(task).or_default() += 1;
    }
    for (i, t) in tasks.list.iter().enumerate().skip(report.rows.len()) {
        if stop() {
            save(file, &report)?;
            return Ok(report);
        }
        report.working_on = Some(t.name.clone());
        save(file, &report)?;
        // Taking turns keeps heat and other programs from favouring one side.
        let order = if i % 2 == 0 {
            [Who::OneWorker, Who::Team]
        } else {
            [Who::Team, Who::OneWorker]
        };
        let mut sides = [None, None];
        for who in order {
            let attempt = solve(who, t);
            if stop() {
                report.working_on = None;
                *report.begun_again.entry(t.name.clone()).or_default() += 1;
                save(file, &report)?;
                return Ok(report);
            }
            sides[usize::from(who == Who::Team)] = Some(scored(attempt, t, score)?);
        }
        let [Some(one_worker), Some(team)] = sides else {
            bail!("a side is missing");
        };
        let word = |s: &Side| if s.fixed { "repaired" } else { "not repaired" };
        say(&format!(
            "{}/{} {}: one worker {}, team {}",
            i + 1,
            tasks.list.len(),
            t.name,
            word(&one_worker),
            word(&team)
        ));
        report.rows.push(Row {
            task: t.name.clone(),
            one_worker,
            team,
        });
        report.working_on = None;
        save(file, &report)?;
    }
    report.result = Some(judge(&report.rows, tasks.list.len()));
    report.finished = Some(now());
    save(file, &report)?;
    Ok(report)
}

/// Where the result for these workers is kept.
pub fn place(home: &Path, crew: &str) -> PathBuf {
    let short: String = crew.chars().take(16).collect();
    home.join("team-tests").join(format!("{short}.json"))
}

/// Whether the team is the default for these workers, and why. Decided again
/// from the counts of every task, never from a saved "passed".
pub fn team_is_default(home: &Path, crew: &str) -> (bool, String) {
    let file = place(home, crew);
    if !file.exists() {
        return (
            false,
            "no comparison of these worker versions has been made yet (`langrad team compare`)"
                .into(),
        );
    }
    let report = match read(&file) {
        Ok(r) => r,
        Err(e) => return (false, format!("the comparison cannot be read: {e:#}")),
    };
    let a = &report.about;
    let names: BTreeSet<&str> = report.rows.iter().map(|r| r.task.as_str()).collect();
    if a.crew != crew || a.format != FORMAT || a.budget != BUDGET {
        return (
            false,
            "the comparison was made with other workers or limits".into(),
        );
    }
    if a.tasks_sha256 != TASKS {
        return (
            false,
            "the comparison used other tasks than those fixed for the decision".into(),
        );
    }
    if names.len() != report.rows.len() || report.rows.len() > a.tasks {
        return (false, "the comparison was changed by hand".into());
    }
    let j = judge(&report.rows, a.tasks);
    (j.passed, j.why)
}

const TEST_MODULE: &str = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n";

/// Write the task as a small Rust project with only the test that may be seen.
pub fn write_project(task: &Task, folder: &Path) -> Result<()> {
    let seen = task.tests.split("#[test]").nth(1).unwrap_or_default();
    fs::create_dir_all(folder.join("src"))?;
    fs::write(
        folder.join("Cargo.toml"),
        "[package]\nname = \"task\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    let mut test = String::new();
    for line in format!("#[test]{}", seen.trim_end()).lines() {
        test += &format!("    {line}\n");
    }
    fs::write(
        folder.join("src/lib.rs"),
        format!("{}{TEST_MODULE}{test}}}\n", task.buggy),
    )?;
    Ok(())
}

/// The corrected code out of a change to such a project.
pub fn code_of(change: &Change) -> Option<String> {
    let file = change.files.iter().find(|f| f.file == "src/lib.rs")?;
    Some(file.after.split_once(TEST_MODULE)?.0.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let p =
                std::env::temp_dir().join(format!("langrad-compare-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn side(fixed: bool) -> Side {
        Side {
            fixed,
            end: "test data".into(),
            used: SMALL,
            answers: 1,
        }
    }
    const SMALL: Budget = Budget {
        seconds: 1,
        tokens: 1,
        tool_calls: 1,
    };

    /// `both`, only the team, only one worker and none, each in functions of three.
    fn rows(both: usize, team: usize, one: usize, none: usize) -> Vec<Row> {
        let kinds = [
            (both, true, true),
            (team, false, true),
            (one, true, false),
            (none, false, false),
        ];
        let all = kinds
            .iter()
            .flat_map(|(n, o, t)| std::iter::repeat_n((*o, *t), *n));
        all.enumerate()
            .map(|(i, (o, t))| Row {
                task: format!("f{}-{}", i % 60, i / 60),
                one_worker: side(o),
                team: side(t),
            })
            .collect()
    }

    fn tasks(n: usize) -> Tasks {
        let list = (0..n)
            .map(|i| Task {
                name: format!("f{i}-1"),
                buggy: "bad".into(),
                fixed: "good".into(),
                tests: String::new(),
            })
            .collect();
        Tasks {
            list,
            sha256: "test data".into(),
        }
    }

    fn attempt(code: &str) -> Attempt {
        Attempt {
            code: Some(code.into()),
            end: "every test passes".into(),
            used: SMALL,
            answers: 1,
        }
    }

    fn score(code: &str, _: &str) -> Result<Outcome> {
        Ok(if code == "good" {
            Outcome::Passed
        } else {
            Outcome::FailedTests
        })
    }

    fn about(t: &Tasks) -> About {
        About::new("crew", vec![], t, "test device")
    }

    #[test]
    fn the_rule_needs_a_clear_gain_on_all_tasks() {
        let clear = judge(&rows(100, 25, 5, 50), 180);
        assert!(clear.passed && clear.low > 0.0, "{clear:?}");
        assert_eq!((clear.one_worker, clear.team), (105, 125));
        assert_eq!((clear.only_one_worker, clear.only_team), (5, 25));
        assert!(clear.low < clear.gain && clear.gain < clear.high);
        // The same gain among many changes both ways may be luck.
        assert!(!judge(&rows(60, 45, 38, 37), 180).passed);
        // Sure but too small to be worth a team
        let small = judge(&rows(100, 5, 0, 75), 180);
        assert!(!small.passed && small.why.contains("not 3 points"));
        assert!(!judge(&rows(100, 5, 25, 50), 180).passed);
        assert!(!judge(&rows(180, 0, 0, 0), 180).passed);
        // Tasks that are not done stay in the denominator.
        let part = judge(&rows(100, 25, 5, 49), 180);
        assert!(!part.passed && part.why.contains("179 of 180"));
        assert!(!judge(&[], 0).passed);
    }

    #[test]
    fn mistakes_in_one_function_count_together() {
        let alone: Vec<Row> = rows(0, 12, 0, 48);
        let mut together = alone.clone();
        for (i, r) in together.iter_mut().enumerate() {
            r.task = format!("g{}-{i}", i / 12);
        }
        assert!(interval(&alone).0 > 0.0);
        assert_eq!(interval(&together).0, 0.0);
        assert_eq!(interval(&alone), interval(&alone));
    }

    #[test]
    fn errors_wrong_answers_and_overspending_are_failures() {
        let f = Folder::new("failures");
        let t = tasks(5);
        let out = f.0.join("r.json");
        let mut solve = |who, t: &Task| match (who, t.name.as_str()) {
            (Who::OneWorker, _) => Ok(attempt("good")),
            (_, "f0-1") => bail!("the model could not be loaded"),
            (_, "f1-1") => Ok(attempt("bad")),
            (_, "f2-1") => Ok(Attempt {
                used: Budget {
                    seconds: BUDGET.seconds + 1,
                    ..SMALL
                },
                ..attempt("good")
            }),
            (_, "f3-1") => Ok(Attempt {
                code: None,
                end: "the time limit was reached".into(),
                ..attempt("")
            }),
            _ => Ok(attempt("good")),
        };
        let r = run(
            &out,
            about(&t),
            &t,
            &|| 7,
            &|| false,
            &mut solve,
            &score,
            &mut |_| {},
        )
        .unwrap();
        let fixed: Vec<bool> = r.rows.iter().map(|r| r.team.fixed).collect();
        assert_eq!(fixed, [false, false, false, false, true]);
        assert!(r.rows[0].team.end.contains("could not be loaded"));
        assert!(r.rows[2].team.end.starts_with("used more than allowed"));
        let j = r.result.unwrap();
        assert_eq!((j.tasks, j.one_worker, j.team), (5, 5, 1));
        assert_eq!(read(&out).unwrap().finished, Some(7));
    }

    #[test]
    fn it_continues_after_a_stop_and_after_a_crash() {
        let f = Folder::new("resume");
        let t = tasks(4);
        let out = f.0.join("r.json");
        let asked = RefCell::new(Vec::new());
        let stopped = Cell::new(false);
        let go = |stop_at: &str, crash_at: &str| {
            stopped.set(false);
            let mut solve = |who, t: &Task| {
                asked.borrow_mut().push((t.name.clone(), who));
                stopped.set(t.name == stop_at);
                assert_ne!(t.name, crash_at, "a crash on purpose");
                Ok(attempt("good"))
            };
            run(
                &out,
                about(&t),
                &t,
                &|| 1,
                &|| stopped.get(),
                &mut solve,
                &score,
                &mut |_| {},
            )
        };
        let r = go("f1-1", "").unwrap();
        assert_eq!((r.rows.len(), r.finished), (1, None));
        assert_eq!(r.begun_again["f1-1"], 1);
        let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| go("", "f2-1")));
        assert!(crashed.is_err());
        assert_eq!(read(&out).unwrap().rows.len(), 2);
        let r = go("", "").unwrap();
        assert_eq!((r.rows.len(), r.begun_again["f2-1"]), (4, 1));
        let count = |n: &str| asked.borrow().iter().filter(|a| a.0 == n).count();
        assert_eq!([count("f0-1"), count("f1-1"), count("f3-1")], [2, 3, 2]);
        // Taking turns
        assert_eq!(asked.borrow()[0].1, Who::OneWorker);
        assert_eq!(asked.borrow()[2].1, Who::Team);
        // Finished: nothing is asked again, and the result cannot be redone.
        let before = asked.borrow().len();
        assert_eq!(go("", "").unwrap(), r);
        assert_eq!(asked.borrow().len(), before);
        // Other workers, or rows changed by hand
        let mut other = about(&t);
        other.crew = "others".into();
        let mut solve = |_, _: &Task| Ok(attempt("good"));
        let mut again = |a| {
            run(
                &out,
                a,
                &t,
                &|| 1,
                &|| false,
                &mut solve,
                &score,
                &mut |_| {},
            )
        };
        assert!(again(other).unwrap_err().to_string().contains("--out"));
        let mut changed = read(&out).unwrap();
        changed.rows.swap(0, 1);
        save(&out, &changed).unwrap();
        assert!(again(about(&t)).is_err());
    }

    #[test]
    fn two_at_once_are_refused() {
        let f = Folder::new("twice");
        let t = tasks(1);
        let out = f.0.join("r.json");
        let mut inner = None;
        let mut solve = |_, _: &Task| {
            let mut never = |_, _: &Task| panic!("must not start");
            let second = run(
                &out,
                about(&t),
                &t,
                &|| 1,
                &|| false,
                &mut never,
                &score,
                &mut |_| {},
            );
            inner = Some(second.unwrap_err().to_string());
            Ok(attempt("good"))
        };
        run(
            &out,
            about(&t),
            &t,
            &|| 1,
            &|| false,
            &mut solve,
            &score,
            &mut |_| {},
        )
        .unwrap();
        assert!(inner.unwrap().contains("already running"));
    }

    #[test]
    fn only_a_passing_result_for_these_workers_changes_the_default() {
        let f = Folder::new("default");
        let home = &f.0;
        assert!(!team_is_default(home, "crew").0);
        let mut report = Report {
            about: About {
                format: FORMAT,
                crew: "crew".into(),
                members: vec![],
                tasks_sha256: TASKS.into(),
                tasks: 180,
                budget: BUDGET,
                device: "test device".into(),
            },
            started: 1,
            finished: Some(2),
            working_on: None,
            begun_again: BTreeMap::new(),
            rows: rows(100, 25, 5, 50),
            result: None,
        };
        let file = place(home, "crew");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let check = |change: &dyn Fn(&mut Report)| {
            let mut r = report.clone();
            change(&mut r);
            save(&file, &r).unwrap();
            team_is_default(home, "crew").0
        };
        assert!(check(&|_| {}));
        assert!(!check(&|r| r.about.crew = "older version".into()));
        assert!(!check(&|r| r.about.tasks_sha256 = "other".into()));
        assert!(!check(&|r| r.about.budget.tokens *= 2));
        assert!(!check(&|r| {
            r.rows.pop();
        }));
        assert!(!check(&|r| r.rows[1] = r.rows[0].clone()));
        // A saved "passed" is not believed.
        report.rows = rows(100, 5, 25, 50);
        report.result = Some(judge(&rows(100, 25, 5, 50), 180));
        save(&file, &report).unwrap();
        assert!(!team_is_default(home, "crew").0);
        fs::write(&file, "{").unwrap();
        assert!(team_is_default(home, "crew").1.contains("cannot be read"));
    }

    #[test]
    fn a_task_becomes_a_project_without_its_hidden_tests() {
        let f = Folder::new("project");
        let task = Task {
            name: "double-1".into(),
            buggy: "pub fn double(n: u32) -> u32 {\n    n + 2\n}\n".into(),
            fixed: String::new(),
            tests: "#[test]\nfn visible() {\n    assert_eq!(double(5), 10);\n}\n\n#[test]\nfn hidden() {\n    assert_eq!(double(7), 14);\n}\n".into(),
        };
        write_project(&task, &f.0).unwrap();
        let text = fs::read_to_string(f.0.join("src/lib.rs")).unwrap();
        assert!(text.contains("fn visible()") && !text.contains("hidden") && !text.contains("14"));
        let all = code::source::functions("src/lib.rs", &text);
        assert_eq!(all.len(), 2, "{text}");
        assert!(!all[0].is_test && all[1].is_test);
    }
}

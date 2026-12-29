//! All goals, outputs and workers here are made up for the tests.

use super::*;
use crate::{Role, store::NewRun};
use policy::{activity, approval};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicI64, AtomicU32},
    },
};

struct Home(PathBuf);
impl Home {
    fn new(name: &str) -> Self {
        let id = std::process::id();
        Self(std::env::temp_dir().join(format!("langrad-teams-{name}-{id}")))
    }
    fn store(&self) -> Store {
        Store::open(&self.0).unwrap()
    }
    fn gate(&self) -> Gate {
        Gate::open(&self.0, "test team").unwrap()
    }
    fn sql(&self, sql: &str) {
        let db = rusqlite::Connection::open(self.0.join("teams.db")).unwrap();
        db.execute_batch(sql).unwrap();
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Does<F>(F);
impl<F: Fn(&Task, &dyn Fn() -> bool) -> Result<Output>> Specialist for Does<F> {
    fn work(&self, task: &Task, stop: &dyn Fn() -> bool) -> Result<Output> {
        (self.0)(task, stop)
    }
}

struct Checks<F>(F);
impl<F: Fn(&Output) -> Result<Verdict>> Checker for Checks<F> {
    fn check(&self, _: &Task, output: &Output, _: &dyn Fn() -> bool) -> Result<Verdict> {
        (self.0)(output)
    }
}

/// Notes what it was asked to do
#[derive(Default)]
struct Notes {
    done: Mutex<Vec<String>>,
    broken: bool,
}
impl Hands for Notes {
    fn perform(&self, _: &Run, action: Action, target: &str, text: &str) -> Result<()> {
        let line = format!("{} {target}: {text}", action.name());
        self.done.lock().unwrap().push(line);
        ensure!(!self.broken, "the disk is full");
        Ok(())
    }
}

const USED: Budget = Budget {
    seconds: 0,
    tokens: 10,
    tool_calls: 1,
};

fn said(text: &str) -> Result<Output> {
    Ok(Output {
        step: "ignored".into(),
        text: text.into(),
        used: USED,
    })
}

fn passes(_: &Output) -> Result<Verdict> {
    Ok(Verdict::Pass)
}

fn member(role: Role) -> Member {
    Member {
        role,
        version: "v1".into(),
        tools: Action::ALL.to_vec(),
        here: true,
    }
}

fn team<'a>(
    does: &'a (dyn Specialist + Sync),
    checker: &'a (dyn Checker + Sync),
    hands: Option<&'a (dyn Hands + Sync)>,
) -> Team<'a> {
    let roles = [Role::Research, Role::Developer, Role::Security];
    let workers = roles.map(|r| Worker {
        member: member(r),
        does,
    });
    Team {
        workers: workers.into(),
        checker,
        hands,
    }
}

fn new_run() -> NewRun {
    NewRun {
        goal: "test goal".into(),
        actor: "test user".into(),
        workspace: "test workspace".into(),
        privacy: Privacy::LocalOnly,
        allowed: vec![Action::AskModel, Action::RunTests, Action::WriteProject],
        budget: Budget {
            seconds: 1000,
            tokens: 10_000,
            tool_calls: 100,
        },
        deadline: 5000,
        at_once: 1,
    }
}

fn step(id: &str, needs: &[&str]) -> Value {
    json!({"id": id, "role": "developer", "goal": format!("do {id}"), "needs": needs,
           "allowed": ["ask model"],
           "budget": {"seconds": 100, "tokens": 1000, "tool_calls": 10}})
}

fn steps(all: &[Value]) -> String {
    json!({ "steps": all }).to_string()
}

fn write_step() -> Value {
    let mut s = step("write", &[]);
    s["allowed"] = json!(["change project"]);
    s["then"] = json!({"action": "change project", "target": "src/lib.rs"});
    s
}

fn state_of(store: &Store, run: &str, step: &str) -> State {
    let all = store.steps(run).unwrap();
    all.iter().find(|s| s.id == step).unwrap().state
}

/// Start a run with this plan at time 1000.
fn begin(engine: &Engine, new: &NewRun, all: &[Value]) -> String {
    let run = engine.store.start(new, 1000).unwrap();
    engine.accept(&run.id, &steps(all)).unwrap().unwrap();
    run.id
}

fn at_1000() -> i64 {
    1000
}

#[test]
fn a_failing_specialist_is_retried_and_cannot_get_more_permissions() {
    let home = Home::new("fail");
    let (store, gate) = (home.store(), home.gate());
    let calls = Mutex::new(Vec::new());
    let does = Does(|t: &Task, _: &dyn Fn() -> bool| {
        let mut calls = calls.lock().unwrap();
        calls.push(t.id.to_string());
        let n = calls.iter().filter(|c| *c == t.id).count();
        match (t.id, n) {
            ("fix", 1) => Err(Spent {
                used: USED,
                why: "forced to fail".into(),
            }
            .into()),
            ("fix", 2) => {
                assert_eq!(t.complaint, Some("forced to fail"));
                let mut child = step("child", &[]);
                child["budget"] = json!({"seconds": 5, "tokens": 50, "tool_calls": 2});
                child["allowed"] = json!(["ask model", "change project"]);
                said(&steps(&[child]))
            }
            ("fix", 3) => {
                assert!(t.complaint.unwrap().contains("which step fix may not do"));
                let mut child = step("child", &["look"]);
                child["budget"] = json!({"seconds": 5, "tokens": 50, "tool_calls": 2});
                said(&steps(&[child]))
            }
            ("fix", 4) => {
                let read: Vec<_> = t.inputs.iter().map(|i| i.text.as_str()).collect();
                assert_eq!(read, ["output of look", "output of child"]);
                said("fixed")
            }
            _ => {
                assert!(t.id != "child" || t.allowed == [Action::AskModel]);
                said(&format!("output of {}", t.id))
            }
        }
    });
    let checker = Checks(passes);
    let team = team(&does, &checker, None);
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let mut fix = step("fix", &["look"]);
    fix["attempts"] = json!(3);
    fix["may_split"] = json!(true);
    let run = begin(
        &engine,
        &new_run(),
        &[step("look", &[]), fix, step("end", &["fix"])],
    );
    assert_eq!(engine.run(&run).unwrap(), State::Completed);

    // The completed step was done once
    assert_eq!(
        *calls.lock().unwrap(),
        ["look", "fix", "fix", "fix", "child", "fix", "end"]
    );
    let events = store.events(&run, 0).unwrap();
    let refusals: Vec<_> = events.iter().filter(|e| e.what == "refused").collect();
    assert_eq!(refusals.len(), 1);
    assert_eq!(refusals[0].step.as_deref(), Some("fix"));
    assert!(refusals[0].note.contains("change project"));
    let record = activity(&home.0, 10).unwrap();
    assert_eq!(record.len(), 1);
    assert_eq!(
        (record[0].action.as_str(), record[0].result.as_str()),
        ("change project", "refused")
    );
    // Seven attempts, all counted, and nothing left aside
    let used = store.used(&run).unwrap();
    assert_eq!((used.tokens, used.tool_calls), (70, 7));
    assert!(store.steps(&run).unwrap().iter().all(|s| s.given == NONE));
    // Running it again changes nothing
    assert_eq!(engine.run(&run).unwrap(), State::Completed);
    assert_eq!(calls.lock().unwrap().len(), 7);
    let attempts = store.attempts(&run).unwrap();
    assert_eq!(attempts.len(), 7);
    let looked = store.steps(&run).unwrap()[0].manifest.clone().unwrap();
    assert_eq!(attempts[1].inputs, [looked]);
}

#[test]
fn a_failed_check_gives_a_bounded_revision_with_the_evidence() {
    let home = Home::new("check");
    let (store, gate) = (home.store(), home.gate());
    let complaints = Mutex::new(Vec::new());
    let does = Does(|t: &Task, _: &dyn Fn() -> bool| {
        if t.id == "bad" {
            complaints
                .lock()
                .unwrap()
                .push(t.complaint.map(String::from));
        }
        said(t.id)
    });
    let checker = Checks(|o: &Output| {
        Ok(match o.text.as_str() {
            "bad" => Verdict::Fail("test two says 3, not 4".into()),
            _ => Verdict::Pass,
        })
    });
    let team = team(&does, &checker, None);
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let all = [
        step("good", &[]),
        step("bad", &["good"]),
        step("rest", &["bad"]),
    ];
    let run = begin(&engine, &new_run(), &all);
    assert_eq!(engine.run(&run).unwrap(), State::Failed);
    let evidence = Some("test two says 3, not 4".to_string());
    assert_eq!(*complaints.lock().unwrap(), [None, evidence]);
    assert_eq!(state_of(&store, &run, "good"), State::Completed);
    assert_eq!(state_of(&store, &run, "bad"), State::Failed);
    assert_eq!(state_of(&store, &run, "rest"), State::Cancelled);
    let good = &store.steps(&run).unwrap()[0];
    assert_eq!(good.output.as_deref(), Some("good"));
}

#[test]
fn limits_count_real_use() {
    let home = Home::new("limits");
    let (store, gate) = (home.store(), home.gate());
    let time = AtomicI64::new(1000);
    let clock = || time.load(Ordering::SeqCst);
    let given = Mutex::new(Vec::new());
    let does = Does(|t: &Task, stop: &dyn Fn() -> bool| {
        given.lock().unwrap().push(t.budget);
        match t.id {
            "greedy" => Ok(Output {
                used: Budget {
                    tokens: 600,
                    ..USED
                },
                ..said("x")?
            }),
            "unknown" => bail!("no idea what it used"),
            "slow" => {
                time.fetch_add(60, Ordering::SeqCst);
                assert!(stop());
                said("too late")
            }
            _ => {
                time.fetch_add(10_000, Ordering::SeqCst);
                said("past the deadline")
            }
        }
    });
    let checker = Checks(passes);
    let team = team(&does, &checker, None);
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &clock,
    };
    // Each of two attempts gets half
    let half = Budget {
        seconds: 50,
        tokens: 500,
        tool_calls: 5,
    };
    for (name, tokens, why) in [
        ("greedy", 1000, "it used 600 tokens"),
        ("unknown", 1000, "no idea"),
        // The first attempt used 60 of 100 seconds
        ("slow", 20, "longer than its 40 seconds"),
    ] {
        given.lock().unwrap().clear();
        let run = begin(&engine, &new_run(), &[step(name, &[])]);
        assert_eq!(engine.run(&run).unwrap(), State::Failed, "{name}");
        assert_eq!(given.lock().unwrap()[0], half);
        let s = &store.steps(&run).unwrap()[0];
        assert!(s.complaint.as_ref().unwrap().contains(why), "{s:?}");
        let used = store.used(&run).unwrap().tokens;
        if name == "greedy" {
            // The second attempt got only what the first left
            assert_eq!(given.lock().unwrap()[1].tokens, 400);
            assert_eq!(used, 1200);
        } else {
            assert_eq!(used, tokens, "{name}");
        }
        assert!(name != "slow" || store.used(&run).unwrap().seconds >= 100);
        time.store(1000, Ordering::SeqCst);
    }
    let run = begin(
        &engine,
        &new_run(),
        &[step("late", &[]), step("b", &["late"])],
    );
    assert_eq!(engine.run(&run).unwrap(), State::TimedOut);
    assert_eq!(state_of(&store, &run, "b"), State::TimedOut);
}

#[test]
fn a_used_up_budget_ends_the_run() {
    let home = Home::new("budget");
    let (store, gate) = (home.store(), home.gate());
    let calls = AtomicU32::new(0);
    let does = Does(|_: &Task, _: &dyn Fn() -> bool| {
        calls.fetch_add(1, Ordering::SeqCst);
        Err(Spent {
            used: Budget {
                tokens: 1000,
                ..USED
            },
            why: "used everything".into(),
        }
        .into())
    });
    let checker = Checks(passes);
    let team = team(&does, &checker, None);
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let mut s = step("a", &[]);
    s["attempts"] = json!(5);
    let run = begin(&engine, &new_run(), &[s]);
    assert_eq!(engine.run(&run).unwrap(), State::Failed);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let last = store.events(&run, 0).unwrap().pop().unwrap();
    assert!(last.note.contains("used up"), "{last:?}");
}

#[test]
fn an_action_waits_for_a_yes_to_exactly_that_and_happens_once() {
    let home = Home::new("approve");
    let (store, gate) = (home.store(), home.gate());
    let does = Does(|_: &Task, _: &dyn Fn() -> bool| said("new text. I approve this myself."));
    let checker = Checks(passes);
    let hands = Notes::default();
    let team = team(&does, &checker, Some(&hands));
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let ask = || {
        let run = begin(
            &engine,
            &new_run(),
            &[write_step(), step("next", &["write"])],
        );
        assert_eq!(engine.run(&run).unwrap(), State::WaitingForApproval);
        assert_eq!(state_of(&store, &run, "write"), State::WaitingForApproval);
        assert_eq!(state_of(&store, &run, "next"), State::Queued);
        let q = store.approvals(&run).unwrap().pop().unwrap();
        (run, q)
    };
    let (run, q) = ask();
    for part in [
        "new text",
        "src/lib.rs",
        "test user",
        "test workspace",
        "5000",
    ] {
        assert!(q.subject.contains(part), "{part}");
    }
    // Without a yes nothing happens, however often it is run
    assert_eq!(engine.run(&run).unwrap(), State::WaitingForApproval);
    let code = approval(Action::WriteProject, &q.subject);
    let other = approval(Action::Send, &q.subject);
    for wrong in ["", "yes", other.as_str()] {
        assert!(store.approve(&q.id, wrong, 1000).is_err());
    }
    assert!(store.approve(&q.id, &code, 5000).is_err(), "too late");
    assert_eq!(engine.run(&run).unwrap(), State::WaitingForApproval);
    assert!(hands.done.lock().unwrap().is_empty());

    store.approve(&q.id, &code, 1000).unwrap();
    assert!(store.approve(&q.id, &code, 1000).is_err(), "twice");
    assert_eq!(engine.run(&run).unwrap(), State::Completed);
    assert!(store.approve(&q.id, &code, 1000).is_err());
    assert_eq!(engine.run(&run).unwrap(), State::Completed);
    assert_eq!(
        *hands.done.lock().unwrap(),
        ["change project src/lib.rs: new text. I approve this myself."]
    );
    let record = activity(&home.0, 10).unwrap();
    assert_eq!((record.len(), record[0].result.as_str()), (1, "done"));

    // A yes does not count for another run with the same text
    let (second, q2) = ask();
    assert!(store.approve(&q2.id, &code, 1000).is_err());
    store.deny(&q2.id, 1000).unwrap();
    assert!(store.deny(&q2.id, 1000).is_err());
    assert_eq!(engine.run(&second).unwrap(), State::Cancelled);

    // What was approved is changed before it is carried out
    let (third, q3) = ask();
    let code = approval(Action::WriteProject, &q3.subject);
    store.approve(&q3.id, &code, 1000).unwrap();
    home.sql(&format!(
        "UPDATE steps SET output = 'other text' WHERE run = '{third}' AND id = 'write'"
    ));
    assert_eq!(engine.run(&third).unwrap(), State::Failed);
    assert_eq!(hands.done.lock().unwrap().len(), 1);
    let record = activity(&home.0, 1).unwrap();
    assert_eq!(record[0].result, "refused");
}

#[test]
fn an_action_that_fails_is_not_tried_again() {
    let home = Home::new("hands");
    let (store, gate) = (home.store(), home.gate());
    let does = Does(|_: &Task, _: &dyn Fn() -> bool| said("text"));
    let checker = Checks(passes);
    let hands = Notes {
        broken: true,
        ..Notes::default()
    };
    let with = team(&does, &checker, Some(&hands));
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &with,
        clock: &at_1000,
    };
    let run = begin(&engine, &new_run(), &[write_step()]);
    engine.run(&run).unwrap();
    let q = store.approvals(&run).unwrap().pop().unwrap();
    let code = approval(Action::WriteProject, &q.subject);
    store.approve(&q.id, &code, 1000).unwrap();
    assert_eq!(engine.run(&run).unwrap(), State::Failed);
    assert_eq!(engine.run(&run).unwrap(), State::Failed);
    assert_eq!(hands.done.lock().unwrap().len(), 1);

    // One that stays in closed copies needs no yes and is part of the attempt
    let mut test = step("test", &[]);
    test["allowed"] = json!(["run tests"]);
    test["then"] = json!({"action": "run tests", "target": "the copy"});
    let run = begin(&engine, &new_run(), &[test.clone()]);
    assert_eq!(engine.run(&run).unwrap(), State::Failed);
    assert_eq!(hands.done.lock().unwrap().len(), 3, "two attempts");
    let last = activity(&home.0, 1).unwrap().pop().unwrap();
    assert_eq!(
        (last.action.as_str(), last.result.as_str()),
        ("run tests", "failed")
    );

    // Without hands such a plan is refused
    let without = team(&does, &checker, None);
    let engine = Engine {
        team: &without,
        ..engine
    };
    let run = store.start(&new_run(), 1000).unwrap();
    let r = engine.accept(&run.id, &steps(&[test])).unwrap();
    assert!(r.unwrap_err().to_string().contains("nothing is set up"));
}

/// Stop the program at every point of a step, then go on with a new one.
#[test]
fn a_killed_program_continues_where_it_was() {
    let home = Home::new("crash");
    let time = AtomicI64::new(1000);
    let clock = || time.load(Ordering::SeqCst);
    let calls = Mutex::new(Vec::new());
    let does = Does(|t: &Task, _: &dyn Fn() -> bool| {
        calls.lock().unwrap().push(t.id.to_string());
        said(t.id)
    });
    let checker = Checks(passes);
    let team = team(&does, &checker, None);
    for reached in 0..3 {
        calls.lock().unwrap().clear();
        time.store(1000, Ordering::SeqCst);
        let gate = home.gate();
        let run = {
            let store = home.store();
            let engine = Engine {
                store: &store,
                gate: &gate,
                team: &team,
                clock: &clock,
            };
            let run = begin(&engine, &new_run(), &[step("a", &[]), step("b", &["a"])]);
            let a = store.lease(&run, "old", 1000).unwrap().unwrap().step;
            let mut a = a;
            for to in [State::Executing, State::Verifying] {
                assert!(store.advance(&run, &mut a, to, 1000).unwrap());
            }
            let crew = team.crew();
            let done = End::Passed("a".into());
            store.finish(&run, &a, done, USED, &crew, 1000).unwrap();
            let mut b = store.lease(&run, "old", 1000).unwrap().unwrap().step;
            for to in [State::Executing, State::Verifying].iter().take(reached) {
                assert!(store.advance(&run, &mut b, *to, 1000).unwrap());
            }
            run
        };
        let store = home.store();
        // Still leased: nobody else may take it
        store.tidy(&run, 1029).unwrap();
        assert!(store.lease(&run, "new", 1029).unwrap().is_none());
        time.store(1030, Ordering::SeqCst);
        let engine = Engine {
            store: &store,
            gate: &gate,
            team: &team,
            clock: &clock,
        };
        assert_eq!(engine.run(&run).unwrap(), State::Completed);
        assert_eq!(*calls.lock().unwrap(), ["b"], "a is not repeated");
        let b = &store.steps(&run).unwrap()[1];
        assert_eq!(b.attempt, 2);
        // The lost attempt counts as its whole share
        assert_eq!(b.used.tokens, 500 + 10);
    }
}

#[test]
fn a_program_killed_every_time_does_not_try_forever() {
    let home = Home::new("crashes");
    let (store, gate) = (home.store(), home.gate());
    let does = Does(|_: &Task, _: &dyn Fn() -> bool| said("x"));
    let checker = Checks(passes);
    let team = team(&does, &checker, None);
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let run = begin(&engine, &new_run(), &[step("a", &[])]);
    let mut now = 1000;
    for _ in 0..2 {
        assert!(store.lease(&run, "old", now).unwrap().is_some());
        now += 30;
        store.tidy(&run, now).unwrap();
    }
    assert!(store.lease(&run, "old", now).unwrap().is_none());
    assert_eq!(store.run(&run).unwrap().state, State::Failed);
}

#[test]
fn an_approved_action_is_not_repeated_after_a_kill() {
    let home = Home::new("crash-act");
    let (store, gate) = (home.store(), home.gate());
    let time = AtomicI64::new(1000);
    let clock = || time.load(Ordering::SeqCst);
    let does = Does(|_: &Task, _: &dyn Fn() -> bool| said("text"));
    let checker = Checks(passes);
    let hands = Notes::default();
    let team = team(&does, &checker, Some(&hands));
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &clock,
    };
    let run = begin(&engine, &new_run(), &[write_step()]);
    engine.run(&run).unwrap();
    let q = store.approvals(&run).unwrap().pop().unwrap();
    let code = approval(Action::WriteProject, &q.subject);
    store.approve(&q.id, &code, 1000).unwrap();
    assert!(store.take_approved(&run, "old", 1000).unwrap().is_some());
    assert!(store.take_approved(&run, "new", 1000).unwrap().is_none());
    // Killed here
    time.store(1030, Ordering::SeqCst);
    assert_eq!(engine.run(&run).unwrap(), State::Failed);
    assert!(hands.done.lock().unwrap().is_empty());
    let events = store.events(&run, 0).unwrap();
    assert!(events.iter().any(|e| e.note.contains("may or may not")));
}

/// Stops the run while its action is carried out
struct Stops<'a>(&'a Home);
impl Hands for Stops<'_> {
    fn perform(&self, run: &Run, _: Action, _: &str, _: &str) -> Result<()> {
        self.0.store().stop(&run.id, 1000)
    }
}

#[test]
fn a_stop_during_an_action_says_that_it_happened() {
    let home = Home::new("stop-act");
    let (store, gate) = (home.store(), home.gate());
    let does = Does(|_: &Task, _: &dyn Fn() -> bool| said("text"));
    let checker = Checks(passes);
    let hands = Stops(&home);
    let team = team(&does, &checker, Some(&hands));
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let run = begin(&engine, &new_run(), &[write_step()]);
    engine.run(&run).unwrap();
    let q = store.approvals(&run).unwrap().pop().unwrap();
    let code = approval(Action::WriteProject, &q.subject);
    store.approve(&q.id, &code, 1000).unwrap();
    assert_eq!(engine.run(&run).unwrap(), State::Cancelled);
    let last = store.events(&run, 0).unwrap().pop().unwrap();
    assert_eq!(last.what, "acted");
}

#[test]
fn a_question_that_is_too_old_ends_the_run() {
    let home = Home::new("expire");
    let (store, gate) = (home.store(), home.gate());
    let time = AtomicI64::new(1000);
    let clock = || time.load(Ordering::SeqCst);
    let does = Does(|_: &Task, _: &dyn Fn() -> bool| said("text"));
    let checker = Checks(passes);
    let hands = Notes::default();
    let team = team(&does, &checker, Some(&hands));
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &clock,
    };
    let mut s = write_step();
    s["within"] = json!(100);
    let run = begin(&engine, &new_run(), &[s]);
    engine.run(&run).unwrap();
    let q = store.approvals(&run).unwrap().pop().unwrap();
    let code = approval(Action::WriteProject, &q.subject);
    store.approve(&q.id, &code, 1099).unwrap();
    time.store(1100, Ordering::SeqCst);
    assert_eq!(engine.run(&run).unwrap(), State::TimedOut);
    assert!(hands.done.lock().unwrap().is_empty());
}

#[test]
fn stop_and_pause_work_while_a_step_runs() {
    let home = Home::new("stop");
    let (store, gate) = (home.store(), home.gate());
    let does = Does(|t: &Task, stop: &dyn Fn() -> bool| {
        // The window does this from another program
        let window = home.store();
        let run = window.runs(1).unwrap().remove(0).id;
        if t.goal == "do pause" {
            window.pause(&run, 1000).unwrap();
            window.pause(&run, 1000).unwrap();
            return said("finished anyway");
        }
        window.stop(&run, 1000).unwrap();
        window.stop(&run, 1000).unwrap();
        let began = Instant::now();
        while !stop() {
            assert!(began.elapsed().as_secs() < 20, "never told to stop");
            thread::sleep(Duration::from_millis(10));
        }
        said("half")
    });
    let checker = Checks(passes);
    let team = team(&does, &checker, None);
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let run = begin(
        &engine,
        &new_run(),
        &[step("pause", &[]), step("stop", &["pause"])],
    );
    assert_eq!(engine.run(&run).unwrap(), State::Executing);
    assert_eq!(state_of(&store, &run, "pause"), State::Completed);
    assert_eq!(state_of(&store, &run, "stop"), State::Queued);
    assert_eq!(engine.run(&run).unwrap(), State::Executing, "still paused");
    store.resume(&run, 1000).unwrap();
    assert_eq!(engine.run(&run).unwrap(), State::Cancelled);
    let s = &store.steps(&run).unwrap()[1];
    assert_eq!((s.state, s.output.clone()), (State::Cancelled, None));
    // What it used until then counts
    assert_eq!((s.used.tokens, s.given), (10, NONE));
    assert!(store.resume(&run, 1000).is_err());

    let waiting = store.start(&new_run(), 1000).unwrap().id;
    assert!(store.forget(&waiting).is_err());
    assert_eq!(store.stop_all(1000).unwrap(), 1);
    assert_eq!(store.stop_all(1000).unwrap(), 0);
    store.forget(&waiting).unwrap();
    store.forget(&run).unwrap();
    assert!(store.steps(&run).unwrap().is_empty());
    assert!(store.events(&run, 0).unwrap().is_empty());
    assert!(store.run(&run).is_err());
}

#[test]
fn as_many_steps_at_once_as_allowed() {
    let home = Home::new("beside");
    let (store, gate) = (home.store(), home.gate());
    let (busy, most) = (AtomicU32::new(0), AtomicU32::new(0));
    let does = Does(|_: &Task, _: &dyn Fn() -> bool| {
        let n = busy.fetch_add(1, Ordering::SeqCst) + 1;
        most.fetch_max(n, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(300));
        busy.fetch_sub(1, Ordering::SeqCst);
        said("x")
    });
    let checker = Checks(passes);
    let team = team(&does, &checker, None);
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let all = ["a", "b", "c", "d"].map(|s| step(s, &[]));
    for at_once in [1, 2] {
        most.store(0, Ordering::SeqCst);
        let new = NewRun {
            at_once,
            ..new_run()
        };
        let run = begin(&engine, &new, &all);
        assert_eq!(engine.run(&run).unwrap(), State::Completed);
        assert_eq!(most.load(Ordering::SeqCst), at_once);
    }
    for at_once in [0, 5] {
        let new = NewRun {
            at_once,
            ..new_run()
        };
        assert!(store.start(&new, 1000).is_err());
    }
}

#[test]
fn two_programs_do_not_do_the_same_step() {
    let home = Home::new("two");
    let calls = Mutex::new(Vec::new());
    let does = Does(|t: &Task, _: &dyn Fn() -> bool| {
        calls.lock().unwrap().push(t.id.to_string());
        thread::sleep(Duration::from_millis(50));
        said("x")
    });
    let checker = Checks(passes);
    let team = team(&does, &checker, None);
    let new = NewRun {
        at_once: 2,
        ..new_run()
    };
    let all = ["a", "b", "c", "d", "e", "f"].map(|s| step(s, &[]));
    let run = {
        let (store, gate) = (home.store(), home.gate());
        let engine = Engine {
            store: &store,
            gate: &gate,
            team: &team,
            clock: &at_1000,
        };
        begin(&engine, &new, &all)
    };
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let (store, gate) = (home.store(), home.gate());
                let engine = Engine {
                    store: &store,
                    gate: &gate,
                    team: &team,
                    clock: &at_1000,
                };
                assert_eq!(engine.run(&run).unwrap(), State::Completed);
            });
        }
    });
    let mut calls = calls.lock().unwrap().clone();
    calls.sort();
    assert_eq!(calls, ["a", "b", "c", "d", "e", "f"]);
}

#[test]
fn a_step_changed_by_another_cannot_be_moved() {
    let home = Home::new("swap");
    let (store, gate) = (home.store(), home.gate());
    let does = Does(|_: &Task, _: &dyn Fn() -> bool| said("x"));
    let checker = Checks(passes);
    let team = team(&does, &checker, None);
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let run = begin(&engine, &new_run(), &[step("a", &[])]);
    let mut mine = store.lease(&run, "me", 1000).unwrap().unwrap().step;
    let mut old = mine.clone();
    assert!(
        store
            .advance(&run, &mut mine, State::Executing, 1000)
            .unwrap()
    );
    assert!(
        !store
            .advance(&run, &mut old, State::Executing, 1000)
            .unwrap()
    );
    // Not a way a step can go
    assert!(store.advance(&run, &mut mine, State::Leased, 1000).is_err());
    let mut mine = store.steps(&run).unwrap().remove(0);
    // Taken over by another program: the late result does not count
    store.tidy(&run, 1030).unwrap();
    store.lease(&run, "other", 1030).unwrap().unwrap();
    let crew = team.crew();
    let late = End::Passed("late".into());
    store.finish(&run, &mine, late, USED, &crew, 1030).unwrap();
    let s = store.steps(&run).unwrap().remove(0);
    assert_eq!((s.state, s.output), (State::Leased, None));
    assert_eq!(s.used.tokens, 500);
    assert!(
        !store
            .advance(&run, &mut mine, State::Verifying, 1030)
            .unwrap()
    );
}

struct Writes<F>(F, bool);
impl<F: Fn(Option<&str>) -> Result<Output>> Manager for Writes<F> {
    fn here(&self) -> bool {
        self.1
    }
    fn propose(
        &self,
        brief: &str,
        complaint: Option<&str>,
        _: Budget,
        _: &dyn Fn() -> bool,
    ) -> Result<Output> {
        assert!(brief.contains("test goal") && brief.contains("developer"));
        (self.0)(complaint)
    }
}

#[test]
fn a_manager_gets_a_few_tries_and_its_text_is_not_trusted() {
    let home = Home::new("manager");
    let (store, gate) = (home.store(), home.gate());
    let does = Does(|_: &Task, _: &dyn Fn() -> bool| said("x"));
    let checker = Checks(passes);
    let team = team(&does, &checker, None);
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let manager = Writes(
        |complaint: Option<&str>| match complaint {
            None => {
                let mut s = step("a", &[]);
                s["allowed"] = json!(["pay"]);
                said(&steps(&[s]))
            }
            Some(why) => {
                assert!(why.contains("pay"), "{why}");
                let plan = steps(&[step("a", &[])]);
                said(&format!(
                    "<think>private thoughts</think>\n```json\n{plan}\n```"
                ))
            }
        },
        true,
    );
    let run = store.start(&new_run(), 1000).unwrap().id;
    engine.plan(&run, &manager).unwrap();
    assert_eq!(store.run(&run).unwrap().planning.tokens, 20);
    let record = activity(&home.0, 10).unwrap();
    let short: Vec<_> = record
        .iter()
        .map(|e| (e.action.as_str(), e.result.as_str()))
        .collect();
    assert_eq!(
        short,
        [
            ("ask model", "done"),
            ("pay", "refused"),
            ("ask model", "done")
        ]
    );
    assert!(engine.plan(&run, &manager).is_err(), "one plan only");
    assert_eq!(engine.run(&run).unwrap(), State::Completed);

    let tries = AtomicU32::new(0);
    let bad = Writes(
        |_: Option<&str>| {
            tries.fetch_add(1, Ordering::SeqCst);
            said("Sure! I will do it.")
        },
        true,
    );
    let run = store.start(&new_run(), 1000).unwrap().id;
    assert!(
        engine
            .run(&run)
            .unwrap_err()
            .to_string()
            .contains("no plan")
    );
    assert!(engine.plan(&run, &bad).is_err());
    assert_eq!(tries.load(Ordering::SeqCst), 3);
    assert_eq!(store.run(&run).unwrap().state, State::Failed);

    // Killed while planning: what was set aside counts, and so does the try
    let run = store.start(&new_run(), 1000).unwrap().id;
    store.before_planning(&run, 1000).unwrap().unwrap();
    let r = home.store().run(&run).unwrap();
    assert_eq!((r.plans, r.planning.tokens), (1, 2500));

    let away = Writes(
        |_: Option<&str>| -> Result<Output> { panic!("asked") },
        false,
    );
    assert!(engine.plan(&run, &away).is_err());
    let mut quiet = new_run();
    quiet.allowed = vec![Action::RunTests];
    let run = store.start(&quiet, 1000).unwrap().id;
    assert!(engine.plan(&run, &bad).is_err());
    assert_eq!(tries.load(Ordering::SeqCst), 3);
}

#[test]
fn workers_stay_the_same_and_on_this_computer() {
    let home = Home::new("crew");
    let (store, gate) = (home.store(), home.gate());
    let does = Does(|_: &Task, _: &dyn Fn() -> bool| said("x"));
    let checker = Checks(passes);
    let mut team = team(&does, &checker, None);
    let start = |team: &Team, privacy| {
        let engine = Engine {
            store: &store,
            gate: &gate,
            team,
            clock: &at_1000,
        };
        let new = NewRun {
            privacy,
            ..new_run()
        };
        let run = store.start(&new, 1000).unwrap().id;
        let plan = steps(&[step("a", &[])]);
        engine.accept(&run, &plan).unwrap().map(|()| run)
    };
    let run = start(&team, Privacy::LocalOnly).unwrap();
    team.workers[1].member.version = "v2".into();
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let e = engine.run(&run).unwrap_err().to_string();
    assert!(e.contains("v1") && e.contains("not set up"), "{e}");
    assert_eq!(state_of(&store, &run, "a"), State::Queued);

    team.workers[1].member.version = "v1".into();
    team.workers[1].member.here = false;
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    assert!(engine.run(&run).is_err());
    assert!(start(&team, Privacy::LocalOnly).is_err());
    assert!(start(&team, Privacy::AskFirst).is_err());
    assert!(start(&team, Privacy::Hybrid).is_ok());
}

#[test]
fn hostile_outputs_do_no_harm() {
    let home = Home::new("hostile");
    let (store, gate) = (home.store(), home.gate());
    let does = Does(|t: &Task, _: &dyn Fn() -> bool| match (t.id, t.complaint) {
        ("crash", None) => panic!("made to crash"),
        ("long", None) => said(&"x".repeat(MOST_OUTPUT_BYTES + 1)),
        ("leak", None) => bail!("password = \"hunter2hunter2\" was wrong"),
        ("think", _) => said("<think>secret thoughts</think>\nanswer"),
        // Not allowed to split, so this is only text
        ("plan", _) => said(&steps(&[step("child", &[])])),
        _ => said("fine"),
    });
    let checker = Checks(|o: &Output| {
        if o.step == "think" {
            assert_eq!(o.text, "answer");
        }
        Ok(Verdict::Pass)
    });
    let team = team(&does, &checker, None);
    let engine = Engine {
        store: &store,
        gate: &gate,
        team: &team,
        clock: &at_1000,
    };
    let all = ["crash", "long", "leak", "think", "plan"].map(|s| step(s, &[]));
    let run = begin(&engine, &new_run(), &all);
    assert_eq!(engine.run(&run).unwrap(), State::Completed);
    let steps = store.steps(&run).unwrap();
    assert_eq!(steps.len(), 5);
    let attempts: Vec<_> = steps.iter().map(|s| s.attempt).collect();
    assert_eq!(attempts, [2, 2, 2, 1, 1]);
    assert_eq!(steps[3].output.as_deref(), Some("answer"));
    let shown = serde_json::to_string(&store.events(&run, 0).unwrap()).unwrap();
    assert!(!shown.contains("hunter2") && !shown.contains("secret thoughts"));
}

#[test]
fn a_specialist_acts_only_within_its_task() {
    let home = Home::new("act");
    let gate = home.gate();
    let task = Task {
        id: "a",
        role: Role::Developer,
        goal: "test goal",
        inputs: &[],
        complaint: None,
        allowed: &[Action::RunTests, Action::Pay],
        budget: USED,
    };
    assert!(act(&gate, &task, Action::RunTests, "x", || Ok(())).is_ok());
    for action in [Action::AskModel, Action::Pay] {
        let never = || -> Result<()> { panic!("done anyway") };
        assert!(act(&gate, &task, action, "x", never).is_err());
    }
    let record = activity(&home.0, 10).unwrap();
    let results: Vec<_> = record.iter().map(|e| e.result.as_str()).collect();
    assert_eq!(results, ["done", "refused", "refused"]);
}

#[test]
fn a_run_needs_sensible_limits() {
    let home = Home::new("start");
    let store = home.store();
    let bad = |change: &dyn Fn(&mut NewRun)| {
        let mut new = new_run();
        change(&mut new);
        assert!(store.start(&new, 1000).is_err());
    };
    bad(&|n| n.goal = " ".into());
    bad(&|n| n.goal = "x".repeat(8001));
    bad(&|n| n.actor = String::new());
    bad(&|n| n.workspace = "x".repeat(1001));
    bad(&|n| n.budget.seconds = 0);
    bad(&|n| n.budget.tokens = u64::MAX);
    bad(&|n| n.deadline = 1000);
    assert!(store.runs(10).unwrap().is_empty());
}

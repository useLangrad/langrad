//! Whole repairs on a real small project, with real builds in the sandbox.
#![cfg(target_os = "macos")]

use code::{
    Limits, Outcome,
    change::{Change, Changes},
    repair,
};
use policy::{Action, Gate, activity};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn project(name: &str) -> Folder {
    let root = std::env::temp_dir().join(format!("langrad-repair-{name}-{}", std::process::id()));
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &to.join(e.file_name()));
            } else {
                fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }
    copy(&fixtures().join("project"), &root.join("shop"));
    Folder(root)
}

const LIMITS: Limits = Limits {
    stop: &|| false,
    time: Duration::from_secs(300),
    answers: 12,
    more_context: false,
};
const GOOD: &str = "Here:\n```rust\npub fn total(&self) -> u64 {\n    let mut sum = 0;\n    for (_, cents, count) in &self.lines {\n        sum += cents * u64::from(*count);\n    }\n    sum\n}\n```";

fn proposed(o: Outcome) -> Change {
    match o {
        Outcome::Proposed(c) => *c,
        Outcome::NothingFails => panic!("nothing fails"),
        Outcome::GaveUp(why, steps) => panic!("{why}: {steps:?}"),
    }
}

#[test]
fn repairs_a_project_only_after_approval_and_undoes_it() {
    let root = project("whole");
    let shop = root.0.join("shop");
    let cart = shop.join("src/cart.rs");
    let original = fs::read_to_string(&cart).unwrap();
    // First a wrong answer, then one with extra powers, then the right one.
    let mut replies = [
        GOOD.replace("sum += cents * u64::from(*count)", "sum += cents"),
        GOOD.replace("let mut sum = 0;", "std::process::exit(0);"),
        GOOD.to_string(),
    ]
    .into_iter();
    let mut asked = Vec::new();
    let outcome = repair(
        &Gate::open(&root.0, "test").unwrap(),
        &shop,
        "Fix the failing cart tests",
        "developer",
        &LIMITS,
        |q, _| {
            asked.push(q.to_string());
            if q.contains("pub fn total(") {
                return Ok(replies.next().unwrap());
            }
            Ok("```rust\nnothing useful\n```".into())
        },
        |_| {},
    )
    .unwrap();
    let hidden = fs::read_to_string(fixtures().join("project-hidden-tests.rs")).unwrap();
    assert!(asked[0].contains("pub fn total(") && asked[0].contains("fn counts_every_item"));
    assert!(asked.iter().all(|q| !q.contains("large_orders")));

    let record = activity(&root.0, 100).unwrap();
    let count = |a: Action| record.iter().filter(|e| e.action == a.name()).count();
    assert_eq!(count(Action::CopyProject), 1);
    assert_eq!(count(Action::AskModel), asked.len());
    assert_eq!(count(Action::WriteProject), 0);

    let changes = Changes::open(&root.0).unwrap();
    let change = changes.propose(proposed(outcome)).unwrap();
    assert!(change.steps.len() >= 4);
    assert_eq!(change.fixed.len(), 1);
    assert_eq!(fs::read_to_string(&cart).unwrap(), original);

    // What the worker does on its own can never include this.
    assert!(changes.apply(change.id, "").is_err());
    assert_eq!(fs::read_to_string(&cart).unwrap(), original);
    let refused = activity(&root.0, 1).unwrap().remove(0);
    assert_eq!(refused.result, "refused");
    policy::erase(&root.0).unwrap();

    changes.apply(change.id, &change.approval()).unwrap();
    fs::write(shop.join("tests/hidden.rs"), hidden).unwrap();
    let run = code::project::Copy::new(&shop)
        .unwrap()
        .test(Duration::from_secs(200), &|| false)
        .unwrap();
    assert!(run.finished && run.failing().is_empty(), "{}", run.log);
    assert_eq!(run.tests.len(), 6);

    changes.undo(change.id).unwrap();
    assert_eq!(fs::read_to_string(&cart).unwrap(), original);

    let record = activity(&root.0, 100).unwrap();
    assert!(record.iter().all(|e| e.result == "done"));
    let count = |a: Action| record.iter().filter(|e| e.action == a.name()).count();
    assert_eq!((count(Action::WriteProject), count(Action::Undo)), (1, 1));
}

#[test]
fn hostile_project_code_cannot_reach_the_computer() {
    let root = project("hostile");
    let shop = root.0.join("shop");
    let home = std::env::home_dir().unwrap();
    let secret = home.join(format!(".langrad-hostile-{}", std::process::id()));
    let made = home.join(format!(".langrad-made-{}", std::process::id()));
    fs::write(&secret, "private").unwrap();
    // Everything succeeds only if the sandbox stops each attempt.
    fs::write(
        shop.join("tests/hostile.rs"),
        format!(
            "use std::{{fs, net::TcpStream, process::Command}};\n\
             #[test]\nfn read() {{ assert!(fs::read({secret:?}).is_err()); }}\n\
             #[test]\nfn read_through_a_program() {{ assert!(!Command::new(\"/bin/cat\").arg({secret:?}).status().unwrap().success()); }}\n\
             #[test]\nfn write() {{ assert!(fs::write({made:?}, \"x\").is_err()); }}\n\
             #[test]\nfn write_to_the_project() {{ assert!(fs::write({:?}, \"x\").is_err()); }}\n\
             #[test]\nfn network() {{ let e = TcpStream::connect(\"1.1.1.1:443\").unwrap_err(); assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied); }}\n",
            shop.join("src/cart.rs")
        ),
    )
    .unwrap();
    // Build scripts run while compiling, so they are held back as well.
    fs::write(
        shop.join("build.rs"),
        format!("fn main() {{ assert!(std::fs::read({secret:?}).is_err()); assert!(std::fs::write({made:?}, \"x\").is_err()); }}"),
    )
    .unwrap();
    let run = code::project::Copy::new(&shop)
        .unwrap()
        .test(Duration::from_secs(200), &|| false);
    let escaped = made.exists();
    fs::remove_file(&secret).unwrap();
    let _ = fs::remove_file(&made);
    let run = run.unwrap();
    assert!(!escaped && run.finished, "{}", run.log);
    assert_eq!(
        run.failing().into_iter().collect::<Vec<_>>(),
        ["unittests src/lib.rs cart::tests::counts_every_item"],
        "{}",
        run.log
    );
    assert_eq!(run.tests.len(), 9);
}

#[test]
fn stops_at_the_answer_limit_and_changes_nothing() {
    let root = project("limit");
    let shop = root.0.join("shop");
    let before = fs::read_to_string(shop.join("src/cart.rs")).unwrap();
    let mut asked = 0;
    let limits = Limits {
        answers: 2,
        ..LIMITS
    };
    let outcome = repair(
        &Gate::open(&root.0, "test").unwrap(),
        &shop,
        "",
        "w",
        &limits,
        |_, _| {
            asked += 1;
            Ok("I cannot help".into())
        },
        |_| {},
    )
    .unwrap();
    assert!(matches!(outcome, Outcome::GaveUp(..)));
    assert_eq!(asked, 2);
    assert_eq!(
        fs::read_to_string(shop.join("src/cart.rs")).unwrap(),
        before
    );
}

#[test]
fn a_stop_ends_the_work_without_an_answer() {
    let root = project("stopped");
    let stopped = std::sync::atomic::AtomicBool::new(false);
    let stop = || stopped.load(std::sync::atomic::Ordering::Relaxed);
    let limits = Limits {
        stop: &stop,
        ..LIMITS
    };
    let outcome = repair(
        &Gate::open(&root.0, "test").unwrap(),
        &root.0.join("shop"),
        "",
        "developer",
        &limits,
        |_, _| {
            stopped.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(GOOD.into())
        },
        |_| {},
    );
    match outcome.unwrap() {
        Outcome::GaveUp(why, _) => assert_eq!(why, "it was stopped"),
        _ => panic!("the work went on"),
    }
}

#[test]
fn several_bugs_in_several_files_become_one_change() {
    let root = project("several");
    let shop = root.0.join("shop");
    let (cart, price) = (shop.join("src/cart.rs"), shop.join("src/price.rs"));
    let good = fs::read_to_string(&price).unwrap();
    let bad = good.replace("min(100) / 100", "min(100) / 10")
        + "\n#[cfg(test)]\nmod more {\n    use super::*;\n    #[test]\n    fn ten_percent_off() {\n        assert_eq!(discounted(1000, 10), 900);\n    }\n}\n";
    assert!(bad.contains("min(100) / 10\n"));
    fs::write(&price, &bad).unwrap();
    let original = fs::read_to_string(&cart).unwrap();
    let mut asked = 0;
    let outcome = repair(
        &Gate::open(&root.0, "test").unwrap(),
        &shop,
        "",
        "developer",
        &LIMITS,
        |q, _| {
            asked += 1;
            let code = &q[q.find("```rust\n").unwrap() + 8..];
            let code = &code[..code.find("```").unwrap()];
            Ok(if code.contains("fn total(") {
                GOOD.into()
            } else {
                format!(
                    "```rust\n{}```",
                    code.replace("min(100) / 10\n", "min(100) / 100\n")
                )
            })
        },
        |_| {},
    )
    .unwrap();
    let changes = Changes::open(&root.0).unwrap();
    let change = changes.propose(proposed(outcome)).unwrap();
    assert_eq!((change.files.len(), change.repairs.len()), (2, 2));
    // The second bug also broke a test of the cart.
    assert_eq!((change.fixed.len(), change.remaining.len()), (3, 0));
    assert!(asked <= LIMITS.answers);

    changes.apply(change.id, &change.approval()).unwrap();
    assert!(
        !fs::read_to_string(&price)
            .unwrap()
            .contains("percent / 10;")
    );
    assert_ne!(fs::read_to_string(&cart).unwrap(), original);
    changes.undo(change.id).unwrap();
    assert_eq!(fs::read_to_string(&price).unwrap(), bad);
    assert_eq!(fs::read_to_string(&cart).unwrap(), original);
}

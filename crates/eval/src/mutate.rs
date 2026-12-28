//! Builds bug-fixing tasks from correct functions by planting small mistakes.
//! A planted mistake is kept only if it compiles and breaks a test.

use crate::{Runner, Task};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

pub struct Family {
    pub name: String,
    pub code: String,
    /// `left => right` pairs
    pub checks: Vec<(String, String)>,
}

/// Parse the `=== name`, code, `---`, checks format.
pub fn parse(text: &str) -> Result<Vec<Family>> {
    let mut out: Vec<Family> = Vec::new();
    for block in text.split("=== ").skip(1) {
        let (name, rest) = block.split_once('\n').context("missing code")?;
        let (code, checks) = rest.split_once("---\n").with_context(|| name.to_string())?;
        let checks = checks
            .lines()
            .map(|l| l.split_once(" => ").map(|(a, b)| (a.into(), b.into())))
            .collect::<Option<Vec<_>>>()
            .with_context(|| format!("{name} has a malformed check"))?;
        ensure!(checks.len() >= 2, "{name} needs at least two checks");
        ensure!(out.iter().all(|f| f.name != name), "{name} appears twice");
        out.push(Family {
            name: name.into(),
            code: code.into(),
            checks,
        });
    }
    ensure!(!out.is_empty(), "no functions found");
    Ok(out)
}

const SWAPS: &[(&str, &str)] = &[
    (" < ", " <= "),
    (" <= ", " < "),
    (" > ", " >= "),
    (" >= ", " > "),
    (" < ", " > "),
    (" > ", " < "),
    (" == ", " != "),
    (" != ", " == "),
    (" && ", " || "),
    (" || ", " && "),
    ("..=", ".."),
    (" + 1", ""),
    (" - 1", ""),
    (" + ", " - "),
    (" - ", " + "),
    (" += ", " -= "),
    (" -= ", " += "),
    (" * ", " + "),
    (" *= ", " += "),
    (" / ", " % "),
    (" % ", " / "),
    (".max(", ".min("),
    (".min(", ".max("),
    (".max()", ".min()"),
    (".min()", ".max()"),
    (".any(", ".all("),
    (".all(", ".any("),
    ("true", "false"),
    ("false", "true"),
    ("if !", "if "),
    ("(!", "("),
    ("| !", "| "),
    (".rev()", ""),
    (".abs()", ""),
    (".trim()", ""),
    ("to_ascii_uppercase", "to_ascii_lowercase"),
    ("to_ascii_lowercase", "to_ascii_uppercase"),
    (".take(", ".skip("),
    ("break;", "continue;"),
    ("continue;", "break;"),
    ("rsplit_once", "split_once"),
];

/// Every single-mistake version of the code, with the kind of mistake.
pub fn mistakes(code: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut offset = 0;
    for line in code.split_inclusive('\n') {
        let at = offset;
        offset += line.len();
        if line.starts_with("///") || line.starts_with("pub fn") {
            continue;
        }
        let mut change = |kind: &str, from: usize, to: usize, new: &str| {
            let text = format!("{}{new}{}", &code[..at + from], &code[at + to..]);
            if text != code && out.iter().all(|(_, t)| *t != text) {
                out.push((kind.to_string(), text));
            }
        };
        for (old, new) in SWAPS {
            for (i, _) in line.match_indices(old) {
                change(&format!("{old}→{new}"), i, i + old.len(), new);
            }
        }
        // Whole numbers standing alone: one more, and one less.
        let b = line.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || c == b'"';
            let alone =
                i > start && (start == 0 || !word(b[start - 1])) && (i == b.len() || !word(b[i]));
            if alone && let Ok(n) = line[start..i].parse::<u64>() {
                change("number up", start, i, &(n + 1).to_string());
                if n > 0 {
                    change("number down", start, i, &(n - 1).to_string());
                }
            }
            i = i.max(start + 1);
        }
        let t = line.trim();
        if t.ends_with(';') && !t.starts_with("let ") && !t.starts_with("return") {
            change("missing line", 0, line.len(), "");
        }
    }
    out
}

/// Fixed shuffling, so the same input always builds the same suite.
fn order(family: &str, text: &str) -> [u8; 32] {
    Sha256::digest(format!("{family}\0{text}")).into()
}

fn tests(checks: &[(String, String)], visible: usize) -> String {
    let line = |(a, b): &(String, String)| format!("    assert_eq!({a}, {b});\n");
    let hidden: String = (0..checks.len())
        .filter(|i| *i != visible)
        .map(|i| line(&checks[i]))
        .collect();
    format!(
        "#[test]\nfn visible() {{\n{}}}\n\n#[test]\nfn hidden() {{\n{hidden}}}\n",
        line(&checks[visible])
    )
}

/// Up to `per_family` tasks from each function, no more than two of one kind.
pub fn build(families: &[Family], per_family: usize, runner: &Runner) -> Result<Vec<Task>> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(HashMap::new());
    let problems = Mutex::new(Vec::new());
    let work = || -> Result<()> {
        while let Some(f) = families.get(next.fetch_add(1, Ordering::Relaxed)) {
            let clean = runner.failing(&f.code, &f.checks)?;
            if clean != Some(vec![]) {
                let p = format!("{} fails its own checks: {clean:?}", f.name);
                problems.lock().expect("no panics").push(p);
                continue;
            }
            let mut all = mistakes(&f.code);
            all.sort_by_key(|(_, text)| order(&f.name, text));
            let mut kinds: HashMap<String, usize> = HashMap::new();
            let mut tasks = Vec::new();
            for (kind, buggy) in all {
                if tasks.len() == per_family {
                    break;
                }
                if kinds.get(&kind).copied().unwrap_or(0) == 2 {
                    continue;
                }
                let Some(failed) = runner.failing(&buggy, &f.checks)? else {
                    continue;
                };
                let Some(first) = failed.first() else {
                    continue;
                };
                *kinds.entry(kind).or_default() += 1;
                tasks.push(Task {
                    name: format!("{}-{}", f.name, tasks.len() + 1),
                    buggy,
                    fixed: f.code.clone(),
                    tests: tests(&f.checks, *first),
                });
            }
            if tasks.is_empty() {
                let p = format!("no usable mistake found for {}", f.name);
                problems.lock().expect("no panics").push(p);
            }
            done.lock()
                .expect("no panics")
                .insert(f.name.clone(), tasks);
        }
        Ok(())
    };
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..6).map(|_| s.spawn(work)).collect();
        threads
            .into_iter()
            .try_for_each(|t| t.join().expect("worker panicked"))
    })?;
    let problems = problems.into_inner()?;
    ensure!(problems.is_empty(), "{}", problems.join("\n"));
    let mut done = done.into_inner()?;
    Ok(families
        .iter()
        .flat_map(|f| done.remove(&f.name).unwrap_or_default())
        .collect())
}

/// Share of five-token sequences two pieces of code have in common,
/// ignoring layout and descriptions.
pub fn similarity(a: &str, b: &str) -> f64 {
    let grams = |code: &str| -> std::collections::HashSet<Vec<String>> {
        let code: String = code
            .lines()
            .filter(|l| !l.starts_with("///"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut words = Vec::new();
        let mut word = String::new();
        for c in code.chars() {
            if c.is_alphanumeric() || c == '_' {
                word.push(c);
                continue;
            }
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            if !c.is_whitespace() {
                words.push(c.to_string());
            }
        }
        words.windows(5).map(<[String]>::to_vec).collect()
    };
    let (a, b) = (grams(a), grams(b));
    let shared = a.intersection(&b).count() as f64;
    shared / (a.len() + b.len()) as f64 * 2.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load_suite;
    use std::path::Path;

    fn read(name: &str) -> Vec<Family> {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/learning");
        parse(&std::fs::read_to_string(p.join(name)).unwrap()).unwrap()
    }

    #[test]
    fn mistakes_are_single_and_skip_the_description() {
        let code = "/// a < b\npub fn f(a: i32) -> bool {\n    a < 10\n}\n";
        let all: Vec<String> = mistakes(code).into_iter().map(|m| m.1).collect();
        assert!(all.contains(&code.replace("a < 10", "a <= 10")));
        assert!(all.contains(&code.replace("10", "11")));
        assert!(all.iter().all(|t| t.starts_with("/// a < b\npub fn f")));
    }

    #[test]
    fn built_suites_match_their_functions() {
        for (name, count) in [("practice", 359), ("exam", 60)] {
            let families = read(&format!("{name}.txt"));
            let file = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("../../fixtures/learning/{name}.jsonl"));
            let tasks = load_suite(&file).unwrap();
            assert_eq!(tasks.len(), count);
            for t in &tasks {
                let family = t.name.rsplit_once('-').unwrap().0;
                let f = families.iter().find(|f| f.name == family).unwrap();
                assert_eq!(t.fixed, f.code);
                assert!(mistakes(&f.code).iter().any(|m| m.1 == t.buggy));
                let hidden = t.tests.split("fn hidden()").nth(1).unwrap();
                for line in hidden.lines().filter(|l| l.contains("assert")) {
                    assert!(!t.prompt().contains(line.trim()), "{}", t.name);
                }
            }
        }
    }

    /// The exam means nothing if practice contains its answers.
    #[test]
    fn practice_and_exam_do_not_overlap() {
        let (practice, exam) = (read("practice.txt"), read("exam.txt"));
        let bugs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bugs");
        let known: Vec<(String, String)> = practice
            .iter()
            .map(|f| (f.name.clone(), f.code.clone()))
            .chain(
                load_suite(&bugs)
                    .unwrap()
                    .into_iter()
                    .map(|t| (t.name, t.fixed)),
            )
            .collect();
        let mut close = Vec::new();
        for e in &exam {
            for (name, code) in &known {
                assert_ne!(&e.name, name);
                let s = similarity(&e.code, code);
                if s >= 0.5 {
                    close.push(format!("{} ~ {name}: {s:.2}", e.name));
                }
            }
        }
        assert!(close.is_empty(), "too similar:\n{}", close.join("\n"));
    }
}

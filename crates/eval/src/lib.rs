//! Scores bug fixes by running hidden tests. The model never sees the hidden
//! tests, and its code runs in a macOS sandbox.

pub mod mutate;
mod sandbox;
pub mod skills;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

pub use sandbox::Runner;

#[derive(Serialize, Deserialize, Clone)]
pub struct Task {
    pub name: String,
    pub buggy: String,
    pub fixed: String,
    pub tests: String,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    FailedTests,
    DoesNotCompile,
    TimedOut,
    NoCode,
}

/// Read one JSON task per line.
pub fn read_tasks(text: &str) -> Result<Vec<Task>> {
    let tasks = text
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<Vec<Task>, _>>()?;
    ensure!(!tasks.is_empty(), "there are no tasks");
    Ok(tasks)
}

/// Read a folder of tasks, or a file with one JSON task per line.
pub fn load_suite(dir: &Path) -> Result<Vec<Task>> {
    if dir.is_file() {
        return read_tasks(&fs::read_to_string(dir)?)
            .with_context(|| format!("reading suite {}", dir.display()));
    }
    let mut tasks = Vec::new();
    for e in fs::read_dir(dir).with_context(|| format!("reading suite {}", dir.display()))? {
        let e = e?;
        if !e.file_type()?.is_dir() {
            continue;
        }
        let read = |f: &str| {
            let p = e.path().join(f);
            fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))
        };
        tasks.push(Task {
            name: e.file_name().to_string_lossy().into_owned(),
            buggy: read("buggy.rs")?,
            fixed: read("fixed.rs")?,
            tests: read("tests.rs")?,
        });
    }
    ensure!(!tasks.is_empty(), "suite {} has no tasks", dir.display());
    tasks.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(tasks)
}

impl Task {
    /// The question put to the model: code and one failing test, nothing hidden.
    pub fn prompt(&self) -> String {
        let visible = self.tests.split("#[test]").nth(1).unwrap_or_default();
        question(&self.buggy, &format!("#[test]{}", visible.trim_end()))
    }
}

/// Ask for a corrected version of `code`, given one failing test.
pub fn question(code: &str, test: &str) -> String {
    format!(
        "This Rust code has a bug.\n\n```rust\n{code}```\n\nThis test fails:\n\n```rust\n{}\n```\n\n\
         Fix the bug. Reply with the complete corrected code in one ```rust block, without tests.",
        test.trim_end()
    )
}

/// The same question with what the test printed and code around the function.
pub fn question_with_context(code: &str, test: &str, printed: &str, related: &str) -> String {
    let mut out = String::new();
    if !related.is_empty() {
        out += &format!(
            "For reference, this is other code of the project:\n\n```rust\n{related}```\n\n"
        );
    }
    if !printed.trim().is_empty() {
        out += &format!(
            "This is what a failing test printed:\n\n```text\n{}\n```\n\n",
            printed.trim()
        );
    }
    out + &question(code, test)
}

impl Task {
    /// The reply a perfect worker would give; what training teaches.
    pub fn answer(&self) -> String {
        format!("```rust\n{}```", self.fixed)
    }
}

/// The first complete fenced code block in a reply. Descriptions of functions
/// can hold examples with fences of their own; those do not end the block.
pub fn extract_code(reply: &str) -> Option<&str> {
    let body = &reply[reply.find("```")? + 3..];
    let body = &body[body.find('\n')? + 1..];
    let ends = |at: &usize| {
        let line = body[..*at].rsplit('\n').next().unwrap_or_default();
        !["//", "/*", "*"]
            .iter()
            .any(|mark| line.trim_start().starts_with(mark))
    };
    let end = body.match_indices("```").map(|(at, _)| at).find(ends)?;
    Some(&body[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_blocks_are_extracted() {
        assert_eq!(extract_code("hi\n```rust\na\nb\n```\nbye"), Some("a\nb\n"));
        assert_eq!(extract_code("```rust\ncut off"), None);
        assert_eq!(extract_code("no code"), None);
        let described = "/// Adds.\n/// ```\n/// f(1);\n/// ```\nfn f() {}\n";
        let reply = format!("Here:\n```rust\n{described}```\n```rust\nother\n```");
        assert_eq!(extract_code(&reply), Some(described));
        assert_eq!(extract_code(&reply[..40]), None);
    }

    #[test]
    fn hidden_tests_never_reach_the_prompt() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bugs");
        for t in load_suite(&root).unwrap() {
            let p = t.prompt();
            let hidden = t.tests.split("fn hidden()").nth(1).unwrap();
            assert!(!p.contains("fn hidden") && p.contains("fn visible"));
            for line in hidden.lines().filter(|l| l.contains("assert")) {
                assert!(!p.contains(line.trim()), "{}: {line}", t.name);
            }
        }
    }
}

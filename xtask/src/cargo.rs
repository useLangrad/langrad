//! Runs the tests of a package and reads what cargo says about them.

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{collections::BTreeSet, path::Path, process::Command};

pub fn command(root: &Path) -> Command {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.current_dir(root);
    c
}

/// The names of the packages in this repository.
pub fn packages(root: &Path) -> Result<BTreeSet<String>> {
    #[derive(Deserialize)]
    struct Meta {
        packages: Vec<Package>,
    }
    #[derive(Deserialize)]
    struct Package {
        name: String,
    }
    let out = command(root)
        .args([
            "metadata",
            "--no-deps",
            "--offline",
            "--format-version",
            "1",
        ])
        .output()
        .context("starting cargo")?;
    ensure!(
        out.status.success(),
        "cargo cannot read this repository: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let meta: Meta = serde_json::from_slice(&out.stdout)?;
    Ok(meta.packages.into_iter().map(|p| p.name).collect())
}

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Outcome {
    pub passed: usize,
    pub failed: Vec<String>,
    /// Name and reason.
    pub ignored: Vec<(String, String)>,
    /// Why the tests did not run to the end, if they did not.
    pub broken: Option<String>,
}

pub fn test(root: &Path, package: &str, more: &[&str]) -> Result<Outcome> {
    println!("  running the tests of {package}");
    let out = command(root)
        .args(["test", "--locked", "--no-fail-fast", "-p", package])
        .args(more)
        .output()
        .context("starting cargo")?;
    let mut found = read(&String::from_utf8_lossy(&out.stdout));
    if !out.status.success() && found.failed.is_empty() {
        let text = String::from_utf8_lossy(&out.stderr);
        let start = text.find("error").unwrap_or(0);
        found.broken = Some(text[start..].chars().take(600).collect());
    }
    Ok(found)
}

fn read(output: &str) -> Outcome {
    let mut o = Outcome::default();
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("test result: ") {
            let passed = rest
                .split(['.', ';'])
                .find_map(|p| p.trim().strip_suffix(" passed")?.parse::<usize>().ok());
            o.passed += passed.unwrap_or(0);
        } else if let Some((name, end)) = line
            .strip_prefix("test ")
            .and_then(|l| l.rsplit_once(" ... "))
        {
            if end == "FAILED" {
                o.failed.push(name.into());
            } else if let Some(reason) = end.strip_prefix("ignored") {
                let reason = reason.trim_start_matches(", ");
                let reason = if reason.is_empty() {
                    "no reason given"
                } else {
                    reason
                };
                o.ignored.push((name.into(), reason.into()));
            }
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_are_read_from_several_programs() {
        let text = "running 3 tests\ntest a::b ... ok\ntest c ... FAILED\n\
            test d ... ignored, needs a graphics card\ntest e ... ignored\n\
            test result: FAILED. 1 passed; 1 failed; 2 ignored; 0 measured; 0 filtered out\n\
            test result: ok. 41 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s\n";
        assert_eq!(
            read(text),
            Outcome {
                passed: 42,
                failed: vec!["c".into()],
                ignored: vec![
                    ("d".into(), "needs a graphics card".into()),
                    ("e".into(), "no reason given".into())
                ],
                broken: None,
            }
        );
        assert_eq!(read("error: could not compile"), Outcome::default());
    }
}

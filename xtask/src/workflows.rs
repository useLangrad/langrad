//! Rules for the files in .github/workflows, which run with the rights of this
//! repository.

use anyhow::{Context, Result, ensure};
use std::{fs, path::Path};

pub fn check(root: &Path) -> Result<String> {
    let mut problems = Vec::new();
    let mut seen = 0;
    let folder = root.join(".github/workflows");
    for entry in fs::read_dir(&folder).context(".github/workflows")? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with('.') || !(name.ends_with(".yml") || name.ends_with(".yaml")) {
            continue;
        }
        seen += 1;
        let text = fs::read_to_string(&path)?;
        problems.extend(look(&text).into_iter().map(|p| format!("{name}: {p}")));
    }
    ensure!(seen > 0, "there are no workflows");
    ensure!(problems.is_empty(), "{}", problems.join("; "));
    Ok(format!("{seen} files"))
}

fn look(text: &str) -> Vec<String> {
    let mut bad = Vec::new();
    if !text.lines().any(|l| l.starts_with("permissions:")) {
        bad.push("no permissions for the whole file, so it gets the default ones".into());
    }
    if text.contains("pull_request_target") {
        bad.push("pull_request_target gives strangers the rights of this repository".into());
    }
    if text.contains("write-all") {
        bad.push("write-all is more than any job needs".into());
    }
    // How far the `run:` is indented whose command we are in.
    let mut command: Option<usize> = None;
    for (n, line) in text.lines().enumerate() {
        let n = n + 1;
        let words = line.split('#').next().unwrap_or_default().trim();
        let step = words.strip_prefix("- ").unwrap_or(words);
        if let Some(action) = step.strip_prefix("uses:") {
            let commit = action.trim().rsplit_once('@').map_or("", |(_, c)| c);
            if commit.len() != 40 || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
                bad.push(format!(
                    "line {n}: {} is not pinned to a commit",
                    action.trim()
                ));
            }
        }
        // Text from outside may only reach a command through its environment.
        let indent = line.len() - line.trim_start().len();
        if !words.is_empty() && command.is_some_and(|start| indent <= start) {
            command = None;
        }
        if step.starts_with("run:") {
            command = Some(indent + words.len() - step.len());
        }
        // What only this repository decides is fine.
        let from_outside = line.split("${{").skip(1).any(|e| {
            let e = e.trim_start();
            !e.starts_with("runner.") && !e.starts_with("matrix.")
        });
        if command.is_some() && from_outside {
            bad.push(format!("line {n}: ${{{{ }}}} inside a command"));
        }
    }
    bad
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "on: push\npermissions:\n  contents: read\njobs:\n  a:\n    runs-on: ${{ matrix.os }}\n    steps:\n      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7\n      - run: echo hi\n";

    #[test]
    fn a_careful_file_passes_and_each_mistake_is_found() {
        assert_eq!(look(GOOD), Vec::<String>::new());
        let after = format!("{GOOD}        env:\n          A: ${{{{ github.ref }}}}\n");
        assert_eq!(look(&after), Vec::<String>::new());
        let ours = GOOD.replace("echo hi", "build ${{ runner.os == 'macOS' && 'x' }}");
        assert_eq!(look(&ours), Vec::<String>::new());
        for (from, to, says) in [
            (
                "@3d3c42e5aac5ba805825da76410c181273ba90b1",
                "@v7",
                "not pinned",
            ),
            ("permissions:", "x:", "no permissions"),
            ("on: push", "on: pull_request_target", "strangers"),
            ("echo hi", "echo ${{ github.head_ref }}", "inside a command"),
            (
                "run: echo hi",
                "run: |\n          a\n\n          b ${{ x }}",
                "inside a command",
            ),
        ] {
            let bad = look(&GOOD.replacen(from, to, 1));
            assert!(bad.len() == 1 && bad[0].contains(says), "{bad:?}");
        }
    }

    #[test]
    fn the_real_files_follow_the_rules() {
        check(&crate::root()).unwrap();
    }
}

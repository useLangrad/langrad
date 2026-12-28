//! Finds real bug fixes in the history of cloned projects: commits that change
//! the body of exactly one function and also change tests. Each is kept only
//! if the old body makes tests fail that pass with the new one.
//!
//! usage: collect FOLDER_OF_CLONES CASES.jsonl [MOST_PER_PROJECT]
//!        collect FOLDER_OF_CLONES CASES.jsonl --prepare NEW_FOLDER
//!
//! The second form writes each project with its bug to NEW_FOLDER/NUMBER, and
//! the file with the real fix next to it as NUMBER.fixed.

use anyhow::{Context, Result, ensure};
use code::{
    project::Copy,
    source::{self, Function},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::Duration,
};

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()?;
    ensure!(out.status.success(), "git {args:?} failed");
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Functions by name and position among those with the same name.
fn table(file: &str, text: &str) -> BTreeMap<(String, bool, usize), (Function, String)> {
    let mut out = BTreeMap::new();
    for f in source::functions(file, text) {
        let n = (0..)
            .find(|n| !out.contains_key(&(f.name.clone(), f.is_test, *n)))
            .expect("some number is free");
        let own = source::text_of(&f, text);
        out.insert((f.name.clone(), f.is_test, n), (f, own));
    }
    out
}

struct Candidate {
    commit: String,
    file: String,
    function: String,
    number: usize,
}

fn candidate(repo: &Path, commit: &str) -> Result<Option<Candidate>> {
    let parent = format!("{commit}^");
    let names = git(
        repo,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            &parent,
            commit,
            "--",
            "*.rs",
        ],
    )?;
    if names.lines().count() > 6 {
        return Ok(None);
    }
    let (mut hit, mut tests) = (None, false);
    for file in names.lines() {
        let read = |c: &str| git(repo, &["show", &format!("{c}:{file}")]).unwrap_or_default();
        let (old, new) = (table(file, &read(&parent)), table(file, &read(commit)));
        for (key, (f, text)) in &new {
            let before = old.get(key).map(|(_, t)| t);
            if before == Some(text) {
                continue;
            }
            if f.is_test {
                tests = true;
                continue;
            }
            let Some(before) = before else {
                return Ok(None);
            };
            if source::meaning(before) == source::meaning(text) {
                continue;
            }
            let changed = before.lines().filter(|l| !text.contains(l)).count()
                + text.lines().filter(|l| !before.contains(l)).count();
            if hit.is_some()
                || source::declaration(before) != source::declaration(text)
                || text.lines().count() > 80
                || changed > 12
            {
                return Ok(None);
            }
            hit = Some(Candidate {
                commit: commit.into(),
                file: file.into(),
                function: key.0.clone(),
                number: key.2,
            });
        }
        if old.keys().any(|k| !k.1 && !new.contains_key(k)) {
            return Ok(None);
        }
    }
    Ok(hit.filter(|_| tests))
}

/// The project with the fix, but this one function as it was before.
fn prepare(repo: &Path, c: &Candidate, to: &Path) -> Result<(String, String)> {
    export(repo, &c.commit, to)?;
    let key = (c.function.clone(), false, c.number);
    let fixed = git(repo, &["show", &format!("{}:{}", c.commit, c.file)])?;
    let old = git(repo, &["show", &format!("{}^:{}", c.commit, c.file)])?;
    let (f, _) = table(&c.file, &fixed).remove(&key).context("function")?;
    let (_, before) = table(&c.file, &old).remove(&key).context("function")?;
    Ok((source::put(&f, &fixed, &before), fixed))
}

fn export(repo: &Path, commit: &str, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    let index = to.with_extension("index");
    let run = |args: &[&str]| -> Result<()> {
        let ok = Command::new("git")
            .arg("-C")
            .arg(repo)
            .env("GIT_INDEX_FILE", &index)
            .args(args)
            .status()?;
        ensure!(ok.success(), "git {args:?} failed");
        Ok(())
    };
    run(&["read-tree", commit])?;
    let r = run(&[
        "checkout-index",
        "-a",
        &format!("--prefix={}/", to.display()),
    ]);
    fs::remove_file(&index)?;
    r?;
    // Downloads libraries but runs none of the project's code. Started from the
    // root folder, so settings inside the project are not read.
    let manifest = to.join("Cargo.toml");
    ensure!(manifest.is_file(), "no Cargo.toml");
    let ok = Command::new("cargo")
        .current_dir("/")
        .args(["fetch", "-q", "--manifest-path"])
        .arg(&manifest)
        .stderr(std::process::Stdio::null())
        .status()?;
    ensure!(ok.success(), "libraries could not be fetched");
    Ok(())
}

fn check(repo: &Path, c: &Candidate, work: &Path) -> Result<Vec<String>> {
    let (buggy, fixed) = prepare(repo, c, work)?;
    let copy = Copy::new(work)?;
    let limit = Duration::from_secs(300);
    copy.write(&c.file, &fixed)?;
    let good = copy.test(limit, &|| false)?;
    ensure!(good.finished, "fixed version does not build or finish");
    copy.write(&c.file, &buggy)?;
    let bad = copy.test(limit, &|| false)?;
    ensure!(bad.finished, "old version does not build");
    let failing: Vec<String> = bad.failing().into_iter().map(str::to_string).collect();
    ensure!(good.improves(&bad), "no test notices the bug");
    Ok(failing)
}

fn prepare_all(clones: &str, cases: &str, to: &str) -> Result<()> {
    fs::create_dir(to)?;
    let to = Path::new(to).canonicalize()?;
    for (i, line) in fs::read_to_string(cases)?.lines().enumerate() {
        let v: serde_json::Value = serde_json::from_str(line)?;
        let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let c = Candidate {
            commit: text("commit"),
            file: text("file"),
            function: text("function"),
            number: v["number"].as_u64().context("number")? as usize,
        };
        let repo = Path::new(clones).join(text("project")).canonicalize()?;
        let project = to.join(i.to_string());
        let (buggy, fixed) = prepare(&repo, &c, &project)?;
        fs::write(project.join(&c.file), buggy)?;
        fs::write(to.join(format!("{i}.fixed")), fixed)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    ensure!(args.len() >= 2, "usage: collect CLONES CASES.jsonl [MOST]");
    if args.get(2).is_some_and(|a| a == "--prepare") {
        return prepare_all(
            &args[0],
            &args[1],
            args.get(3).context("give a new folder")?,
        );
    }
    let most: usize = args.get(2).map_or(Ok(3), |s| s.parse())?;
    let mut repos: Vec<PathBuf> = fs::read_dir(&args[0])?
        .map(|e| Ok(e?.path().canonicalize()?))
        .collect::<Result<_>>()?;
    repos.retain(|r| r.join(".git").is_dir());
    repos.sort();
    let queue = Mutex::new(repos.into_iter());
    let out = Mutex::new(fs::File::create(&args[1])?);
    let temp = std::env::temp_dir().canonicalize()?;
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                loop {
                    let Some(repo) = queue.lock().unwrap().next() else {
                        break;
                    };
                    let name = repo.file_name().unwrap().to_string_lossy().into_owned();
                    let log = git(&repo, &["log", "--no-merges", "-n1500", "--format=%H", "--", "*.rs"])
                        .unwrap_or_default();
                    let found: Vec<Candidate> = log
                        .lines()
                        .filter_map(|c| candidate(&repo, c).ok().flatten())
                        .collect();
                    eprintln!("{name}: {} candidates", found.len());
                    let mut kept = 0;
                    for c in found.iter().take(most * 5) {
                        if kept == most {
                            break;
                        }
                        let work = temp.join(format!("langrad-collect-{}-{name}", std::process::id()));
                        let result = check(&repo, c, &work);
                        let _ = fs::remove_dir_all(&work);
                        match result {
                            Err(e) => eprintln!("  {name} {} no: {e:#}", &c.commit[..8]),
                            Ok(failing) => {
                                kept += 1;
                                let case = json!({"project": name, "commit": c.commit, "file": c.file,
                                    "function": c.function, "number": c.number, "failing": failing});
                                writeln!(out.lock().unwrap(), "{case}").unwrap();
                                eprintln!("  {name} {} KEPT {}", &c.commit[..8], c.function);
                            }
                        }
                    }
                }
            });
        }
    });
    Ok(())
}

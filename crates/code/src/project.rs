//! A private copy of the user's project, and running its tests there.

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

const MOST_BYTES: u64 = 500_000_000;

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Files that usually hold secrets are never copied.
fn looks_secret(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with(".env")
        || n.starts_with("id_rsa")
        || n.starts_with("id_ed25519")
        || n.contains("credential")
        || [".pem", ".key", ".p12", ".pfx"]
            .iter()
            .any(|e| n.ends_with(e))
}

static COPIES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Erase all copies now, for a program that is about to end at once.
pub fn remove_copies() {
    for root in COPIES.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
        let _ = fs::remove_dir_all(root);
    }
}

/// Removed when dropped. The project is in `project`, everything the build
/// writes is in `build`, and what the tests print goes to `outside`, which
/// the tests themselves cannot write to.
pub struct Copy {
    root: PathBuf,
    rust: PathBuf,
    /// Not copied: links, secrets and unusual files
    pub skipped: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct TestRun {
    /// Test name, with the test program it belongs to, and whether it passed
    pub tests: BTreeMap<String, bool>,
    /// What failing tests printed
    pub messages: BTreeMap<String, String>,
    pub finished: bool,
    pub log: String,
}

impl TestRun {
    pub fn failing(&self) -> BTreeSet<&str> {
        self.tests
            .iter()
            .filter(|(_, ok)| !**ok)
            .map(|(n, _)| n.as_str())
            .collect()
    }

    /// Whether `self` fixes at least one failure in `before` and breaks
    /// nothing: every test that existed still exists, and none got worse.
    pub fn improves(&self, before: &TestRun) -> bool {
        self.finished
            && self.failing().len() < before.failing().len()
            && before
                .tests
                .iter()
                .all(|(n, ok)| self.tests.get(n).is_some_and(|now| *now || !*ok))
    }
}

/// Read cargo's own test output.
pub fn read_tests(log: &str) -> TestRun {
    let mut run = TestRun {
        log: log.to_string(),
        ..TestRun::default()
    };
    let (mut program, mut message) = (String::new(), None::<String>);
    let (mut started, mut ended) = (0, 0);
    // A test whose result comes later, after something else it printed
    let mut waiting = None::<String>;
    for line in log.lines() {
        let t = line.trim();
        if let Some(p) = t.strip_prefix("Running ") {
            program = p.split(" (").next().unwrap_or(p).to_string();
        } else if let Some(p) = t.strip_prefix("Doc-tests ") {
            program = format!("doc {p}");
        } else if line.starts_with("running ") && (t.ends_with(" test") || t.ends_with(" tests")) {
            (started, message) = (started + 1, None);
        } else if line.starts_with("test result: ") {
            (ended, message) = (ended + 1, None);
        } else if let Some((name, result)) = line
            .strip_prefix("test ")
            .and_then(|r| r.rsplit_once(" ... "))
        {
            let name = format!("{program} {name}");
            match result {
                "ok" | "FAILED" => {
                    run.tests.insert(name, result == "ok");
                }
                r if r.starts_with("ignored") => {}
                _ => waiting = Some(name),
            }
        } else if (line == "ok" || line == "FAILED") && waiting.is_some() {
            run.tests
                .extend(waiting.take().map(|name| (name, line == "ok")));
        } else if let Some(name) = line
            .strip_prefix("---- ")
            .and_then(|r| r.strip_suffix(" stdout ----"))
        {
            message = Some(format!("{program} {name}"));
        } else if let Some(m) = &message {
            let text = run.messages.entry(m.clone()).or_default();
            if text.len() < 600 && !t.starts_with("note:") && t != "failures:" {
                *text += &format!("{line}\n");
            }
        }
    }
    run.finished = started > 0 && started == ended;
    run
}

impl Copy {
    pub fn new(workspace: &Path) -> Result<Self> {
        static N: AtomicU32 = AtomicU32::new(0);
        ensure!(
            workspace.join("Cargo.toml").is_file(),
            "{} is not a Rust project (no Cargo.toml)",
            workspace.display()
        );
        let root = std::env::temp_dir().canonicalize()?.join(format!(
            "langrad-code-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root)?;
        COPIES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(root.clone());
        let mut copy = Self {
            root,
            rust: sandbox::rust_folder()?,
            skipped: Vec::new(),
        };
        for d in ["work/project", "work/build", "work/cargo", "outside"] {
            fs::create_dir_all(copy.root.join(d))?;
        }
        // Downloaded libraries are shared read-only; login details are not.
        if let Some(cargo) = cargo_home() {
            for d in ["registry", "git"] {
                if cargo.join(d).is_dir() {
                    std::os::unix::fs::symlink(
                        cargo.join(d).canonicalize()?,
                        copy.root.join("work/cargo").join(d),
                    )?;
                }
            }
        }
        let mut bytes = 0;
        copy.fill(workspace, Path::new(""), &mut bytes)?;
        Ok(copy)
    }

    fn fill(&mut self, from: &Path, inner: &Path, bytes: &mut u64) -> Result<()> {
        for e in fs::read_dir(from.join(inner))? {
            let e = e?;
            let rel = inner.join(e.file_name());
            let name = e.file_name().to_string_lossy().into_owned();
            let kind = e.file_type()?;
            if kind.is_dir() {
                if !matches!(name.as_str(), "target" | ".git" | "node_modules") {
                    fs::create_dir(self.project().join(&rel))?;
                    self.fill(from, &rel, bytes)?;
                }
            } else if kind.is_file() && !looks_secret(&name) {
                *bytes += e.metadata()?.len();
                ensure!(*bytes <= MOST_BYTES, "the project is larger than 500 MB");
                fs::copy(e.path(), self.project().join(&rel))?;
            } else {
                self.skipped.push(rel.display().to_string());
            }
        }
        Ok(())
    }

    pub fn project(&self) -> PathBuf {
        self.root.join("work/project")
    }

    pub fn read(&self, file: &str) -> Result<String> {
        fs::read_to_string(self.project().join(file)).with_context(|| format!("reading {file}"))
    }

    pub fn write(&self, file: &str, text: &str) -> Result<()> {
        fs::write(self.project().join(file), text).with_context(|| format!("writing {file}"))
    }

    /// Every Rust file, sorted.
    pub fn rust_files(&self) -> Result<Vec<String>> {
        fn walk(root: &Path, inner: &Path, out: &mut Vec<String>) -> Result<()> {
            for e in fs::read_dir(root.join(inner))? {
                let e = e?;
                let rel = inner.join(e.file_name());
                if e.file_type()?.is_dir() {
                    walk(root, &rel, out)?;
                } else if rel.extension().is_some_and(|x| x == "rs") {
                    out.extend(rel.to_str().map(str::to_string));
                }
            }
            Ok(())
        }
        let mut out = Vec::new();
        walk(&self.project(), Path::new(""), &mut out)?;
        out.sort();
        Ok(out)
    }

    /// Build and run all tests in the sandbox. A build failure gives a run
    /// that did not finish.
    pub fn test(&self, limit: Duration, stop: &dyn Fn() -> bool) -> Result<TestRun> {
        let work = self.root.join("work");
        let (build, cargo) = (work.join("build"), work.join("cargo"));
        let mut readable = vec![self.rust.clone()];
        if let Some(home) = cargo_home() {
            for d in ["registry", "git"] {
                readable.extend(home.join(d).canonicalize());
            }
        }
        let path = format!("{}/bin:/usr/bin:/bin", self.rust.display());
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let run = sandbox::run(&sandbox::Job {
            work: &work,
            folder: &self.project(),
            readable: &readable,
            program: &self.rust.join("bin/cargo"),
            args: &[
                "test",
                "--workspace",
                // Examples in documentation are left out: each one is built
                // separately, which takes minutes in larger projects.
                "--tests",
                "--offline",
                "--no-fail-fast",
                "--color=never",
                "--jobs=4",
                "--",
                "--test-threads=1",
            ],
            env: &[
                ("PATH", &path),
                ("HOME", &text(&work)),
                ("CARGO_HOME", &text(&cargo)),
                ("CARGO_TARGET_DIR", &text(&build)),
                ("CARGO_INCREMENTAL", "0"),
            ],
            may_fork: true,
            log: &self.root.join("outside/tests.log"),
            limit,
            stop,
            file_megabytes: 1024,
        })?;
        Ok(match run {
            None => TestRun {
                log: format!(
                    "the tests were stopped, or took longer than {} seconds",
                    limit.as_secs()
                ),
                ..TestRun::default()
            },
            Some((_, log)) => read_tests(&log),
        })
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn cargo_home() -> Option<PathBuf> {
    std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".cargo")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "   Compiling a v0.1.0\n     Running unittests src/lib.rs (target/debug/deps/a-1)\n\nrunning 2 tests\ntest tests::x ... ok\ntest tests::y ... FAILED\n\nfailures:\n\n---- tests::y stdout ----\nthread 'tests::y' panicked at src/lib.rs:9:9:\nassertion failed\nnote: run with\n\n\nfailures:\n    tests::y\n\ntest result: FAILED. 1 passed; 1 failed\n\n     Running tests/b.rs (target/debug/deps/b-1)\n\nrunning 1 test\ntest y ... ok\n\ntest result: ok. 1 passed\n";

    #[test]
    fn reads_test_results() {
        let run = read_tests(LOG);
        assert!(run.finished);
        assert_eq!(run.tests.len(), 3);
        assert_eq!(
            run.failing().into_iter().collect::<Vec<_>>(),
            ["unittests src/lib.rs tests::y"]
        );
        assert!(run.messages["unittests src/lib.rs tests::y"].contains("assertion failed"));
        assert!(!read_tests("error: could not compile").finished);
        assert!(!read_tests(&LOG[..LOG.len() - 30]).finished);
    }

    #[test]
    fn output_in_the_middle_of_a_result_is_skipped() {
        let run = read_tests(
            "running 2 tests\ntest a ... cat: x: no\nok\ntest b ... noise\nFAILED\ntest result: FAILED.",
        );
        let results: Vec<_> = run.tests.values().copied().collect();
        assert_eq!(results, [true, false]);
    }

    #[test]
    fn a_fix_may_not_break_or_remove_other_tests() {
        let run = |tests: &[(&str, bool)]| TestRun {
            tests: tests.iter().map(|(n, ok)| (n.to_string(), *ok)).collect(),
            finished: true,
            ..TestRun::default()
        };
        let before = run(&[("a", true), ("b", false), ("c", false)]);
        assert!(run(&[("a", true), ("b", true), ("c", false)]).improves(&before));
        assert!(!run(&[("a", false), ("b", true), ("c", true)]).improves(&before));
        assert!(!run(&[("b", true), ("c", true)]).improves(&before));
        assert!(!before.improves(&before));
    }

    #[test]
    fn secrets_are_recognised() {
        for s in [
            ".env",
            ".env.local",
            "id_rsa",
            "server.pem",
            "aws_credentials",
        ] {
            assert!(looks_secret(s), "{s}");
        }
        assert!(!looks_secret("lib.rs") && !looks_secret("keyboard.rs"));
    }
}

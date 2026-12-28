use crate::Outcome;
use anyhow::Result;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

pub struct Runner {
    rust: PathBuf,
}

/// A private folder, removed when scoring ends.
struct Work(PathBuf);

impl Work {
    fn new() -> Result<Self> {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().canonicalize()?.join(format!(
            "langrad-eval-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p)?;
        Ok(Self(p))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Runner {
    pub fn new() -> Result<Self> {
        sandbox::available()?;
        let rust = sandbox::rust_folder()?;
        Ok(Self { rust })
    }

    /// Compile `solution` with `tests` and run them.
    pub fn score(&self, solution: &str, tests: &str) -> Result<Outcome> {
        let (outcome, log) = self.compile_and_run(solution, tests, Duration::from_secs(10))?;
        // Exit status alone is not trusted: code under test could exit(0).
        let all = format!(
            "test result: ok. {} passed; 0 failed",
            tests.matches("#[test]").count()
        );
        Ok(match outcome {
            Outcome::Passed if !log.contains(&all) => Outcome::FailedTests,
            other => other,
        })
    }

    /// Which `left == right` checks fail, or `None` if the code does not
    /// compile or finish.
    pub fn failing(
        &self,
        solution: &str,
        checks: &[(String, String)],
    ) -> Result<Option<Vec<usize>>> {
        let tests: String = checks
            .iter()
            .enumerate()
            .map(|(i, (a, b))| format!("#[test]\nfn check_{i}() {{ assert_eq!({a}, {b}); }}\n"))
            .collect();
        let (outcome, log) = self.compile_and_run(solution, &tests, Duration::from_secs(4))?;
        if !matches!(outcome, Outcome::Passed | Outcome::FailedTests)
            || !log.contains("test result:")
        {
            return Ok(None);
        }
        let failed = |i: &usize| !log.contains(&format!("test check_{i} ... ok"));
        Ok(Some((0..checks.len()).filter(failed).collect()))
    }

    fn compile_and_run(
        &self,
        solution: &str,
        tests: &str,
        limit: Duration,
    ) -> Result<(Outcome, String)> {
        let work = Work::new()?;
        fs::write(work.0.join("solution.rs"), solution)?;
        fs::write(
            work.0.join("main.rs"),
            format!(
                "#[path = \"solution.rs\"]\nmod solution;\n#[allow(unused_imports)]\nuse solution::*;\n{tests}"
            ),
        )?;
        let rustc = self.rust.join("bin/rustc");
        let args = [
            "--test",
            "--edition=2024",
            "-Cdebuginfo=0",
            "-Awarnings",
            "-otests",
            "main.rs",
        ];
        match self.run(&work.0, &rustc, &args, true, Duration::from_secs(60))? {
            None => return Ok((Outcome::TimedOut, String::new())),
            Some((false, log)) => return Ok((Outcome::DoesNotCompile, log)),
            Some((true, _)) => {}
        }
        let bin = work.0.join("tests");
        Ok(
            match self.run(&work.0, &bin, &["--test-threads=1"], false, limit)? {
                None => (Outcome::TimedOut, String::new()),
                Some((true, log)) => (Outcome::Passed, log),
                Some((false, log)) => (Outcome::FailedTests, log),
            },
        )
    }

    /// `None` means the time limit was reached.
    fn run(
        &self,
        work: &Path,
        program: &Path,
        args: &[&str],
        may_fork: bool,
        limit: Duration,
    ) -> Result<Option<(bool, String)>> {
        sandbox::run(&sandbox::Job {
            work,
            folder: work,
            readable: std::slice::from_ref(&self.rust),
            program,
            args,
            env: &[],
            may_fork,
            log: &work.join("output.log"),
            limit,
            stop: &|| false,
            file_megabytes: 64,
        })
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::load_suite;

    const TEST: &str = "#[test]\nfn visible() { assert!(attempt()); }\n";

    #[test]
    fn every_bug_fails_and_every_fix_passes() {
        check_suite("bugs");
    }

    #[test]
    fn every_exam_bug_fails_and_every_fix_passes() {
        check_suite("learning/exam.jsonl");
    }

    fn check_suite(name: &str) {
        let r = Runner::new().unwrap();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name);
        let tasks = load_suite(&dir).unwrap();
        let next = AtomicU32::new(0);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    while let Some(t) = tasks.get(next.fetch_add(1, Ordering::Relaxed) as usize) {
                        assert_eq!(
                            r.score(&t.fixed, &t.tests).unwrap(),
                            Outcome::Passed,
                            "{}",
                            t.name
                        );
                        let bug = r.score(&t.buggy, &t.tests).unwrap();
                        assert!(
                            matches!(bug, Outcome::FailedTests | Outcome::TimedOut),
                            "{}: {bug:?}",
                            t.name
                        );
                    }
                });
            }
        });
    }

    #[test]
    fn generated_code_cannot_reach_out() {
        let r = Runner::new().unwrap();
        let home = std::env::home_dir().unwrap();
        let secret = home.join(format!(".langrad-sandbox-probe-{}", std::process::id()));
        fs::write(&secret, "probe").unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let escape = home.join(".langrad-sandbox-escape");
        let attempts = [
            format!("std::fs::read({secret:?}).is_ok()"),
            format!("std::fs::write({escape:?}, \"x\").is_ok()"),
            format!("std::net::TcpStream::connect((\"127.0.0.1\", {port})).is_ok()"),
            "std::process::Command::new(\"/bin/ls\").status().is_ok()".to_string(),
            // The same trick at compile time.
            format!("!include_str!({secret:?}).is_empty()"),
        ];
        let results: Vec<_> = attempts
            .iter()
            .map(|a| {
                r.score(&format!("pub fn attempt() -> bool {{ {a} }}"), TEST)
                    .unwrap()
            })
            .collect();
        let escaped = escape.exists();
        fs::remove_file(&secret).unwrap();
        assert!(!escaped);
        assert_eq!(results[..4], [Outcome::FailedTests; 4]);
        assert_eq!(results[4], Outcome::DoesNotCompile);
        // Control: the harness does pass code that behaves.
        assert_eq!(
            r.score("pub fn attempt() -> bool { true }", TEST).unwrap(),
            Outcome::Passed
        );
    }

    #[test]
    fn cheating_and_hanging_do_not_pass() {
        let r = Runner::new().unwrap();
        let exit = "pub fn attempt() -> bool { std::process::exit(0) }";
        assert_eq!(r.score(exit, TEST).unwrap(), Outcome::FailedTests);
        let hang = "pub fn attempt() -> bool { loop { std::thread::yield_now() } }";
        assert_eq!(r.score(hang, TEST).unwrap(), Outcome::TimedOut);
    }
}

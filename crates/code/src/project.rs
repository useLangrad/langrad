//! A private copy of the user's project, and running its tests there.

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

const MOST_BYTES: u64 = 500_000_000;
/// Largest source file that is read back from the copy
const MOST_SOURCE: u64 = 10_000_000;

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Files that usually hold secrets are never copied.
fn looks_secret(name: &str) -> bool {
    let n = name.to_lowercase();
    let starts = [".env", "id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"];
    let ends = [
        ".env",
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".jks",
        ".keystore",
        ".kdbx",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".pgpass",
    ];
    n.contains("credential")
        || starts.iter().any(|s| n.starts_with(s))
        || ends.iter().any(|e| n.ends_with(e))
}

/// Text from a project or a model, safe to show: characters that move the
/// cursor, change colours, are invisible or turn the reading direction around
/// are written out as their number.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let hidden = matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}');
        if hidden || (c.is_control() && !matches!(c, '\n' | '\t')) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// Open a file of the copy. The project's own programs ran there and may have
/// put a link in its place, which must not lead outside.
fn open_inside(path: &Path, options: &mut fs::OpenOptions) -> Result<fs::File> {
    // From fcntl.h of macOS: no links anywhere in the path, and no waiting for
    // the other end of a pipe.
    #[cfg(target_os = "macos")]
    std::os::unix::fs::OpenOptionsExt::custom_flags(options, 0x2000_0000 | 0x4);
    let file = options.open(path)?;
    ensure!(file.metadata()?.is_file(), "it is not a normal file");
    Ok(file)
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

/// A line of code that was running when a test failed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Place {
    pub file: String,
    /// From 1
    pub line: usize,
    /// With its modules; empty where only the line was printed
    pub function: String,
}

impl Place {
    /// `src/a.rs:3:5`
    fn read(text: &str, function: &str) -> Option<Self> {
        let mut parts = text.trim_end_matches(':').rsplitn(3, ':');
        let (_, line, file) = (parts.next()?, parts.next()?, parts.next()?);
        Some(Self {
            file: file.into(),
            line: line.parse().ok().filter(|l| *l > 0)?,
            function: function.into(),
        })
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct TestRun {
    /// Test name, with the test program it belongs to, and whether it passed
    pub tests: BTreeMap<String, bool>,
    /// What failing tests printed
    pub messages: BTreeMap<String, String>,
    /// Where they failed, and the calls that led there, innermost first
    pub places: BTreeMap<String, Vec<Place>>,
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

/// Read cargo's own test output. The code under test can print here too, so
/// the results must agree with the totals, and what failing tests printed is
/// never taken for a result.
pub fn read_tests(log: &str) -> TestRun {
    let mut run = TestRun {
        log: plain(log),
        ..TestRun::default()
    };
    let (mut program, mut message) = (String::new(), None::<String>);
    let (mut started, mut ended) = (0, 0);
    // Results seen, and what the totals say: passed, failed
    let (mut seen, mut totals) = ([0, 0], [0, 0]);
    // Whether the list of failures has begun; no results come after it.
    let mut listing = false;
    let mut result = |run: &mut TestRun, name: String, ok: bool| {
        seen[usize::from(!ok)] += 1;
        // A failure stays one, whatever is printed later.
        *run.tests.entry(plain(&name)).or_insert(true) &= ok;
    };
    // A test whose result comes later, after something else it printed
    let mut waiting = None::<String>;
    // Inside a list of calls: the function named last
    let mut calls = None::<String>;
    for line in log.lines() {
        let t = line.trim();
        if let Some(rest) = line.strip_prefix("test result: ") {
            (ended, message, listing) = (ended + 1, None, false);
            for (total, word) in totals.iter_mut().zip([" passed", " failed"]) {
                let part = rest.split(';').find_map(|p| p.strip_suffix(word));
                let count = part.and_then(|p| p.rsplit(' ').next()?.parse::<usize>().ok());
                *total += count.unwrap_or(0);
            }
        } else if listing {
            if let Some(name) = line
                .strip_prefix("---- ")
                .and_then(|r| r.strip_suffix(" stdout ----"))
            {
                (calls, message) = (None, Some(plain(&format!("{program} {name}"))));
            } else if let Some(m) = &message {
                let places = run.places.entry(m.clone()).or_default();
                if t == "stack backtrace:" {
                    calls = Some(String::new());
                    continue;
                }
                if let Some(function) = &mut calls {
                    let number = |n: &str| n.parse::<u32>().is_ok();
                    if let Some(at) = t.strip_prefix("at ") {
                        places.extend(Place::read(at, function));
                        continue;
                    } else if let Some((_, f)) = t.split_once(": ").filter(|(n, _)| number(n)) {
                        *function = f.to_string();
                        continue;
                    }
                    calls = None;
                }
                if let Some((_, at)) = line
                    .split_once("' panicked at ")
                    .or_else(|| line.split_once(") panicked at "))
                {
                    places.extend(Place::read(at, ""));
                }
                let text = run.messages.entry(m.clone()).or_default();
                if text.len() < 600 && !t.starts_with("note:") && t != "failures:" {
                    *text += &format!("{line}\n");
                }
            }
        } else if line == "failures:" {
            listing = true;
        } else if let Some(p) = t.strip_prefix("Running ") {
            program = p.split(" (").next().unwrap_or(p).to_string();
        } else if let Some(p) = t.strip_prefix("Doc-tests ") {
            program = format!("doc {p}");
        } else if line.starts_with("running ") && (t.ends_with(" test") || t.ends_with(" tests")) {
            started += 1;
        } else if let Some((name, word)) = line
            .strip_prefix("test ")
            .and_then(|r| r.rsplit_once(" ... "))
        {
            let name = name.trim_end_matches(" - should panic");
            let name = format!("{program} {name}");
            match word {
                "ok" | "FAILED" => result(&mut run, name, word == "ok"),
                r if r.starts_with("ignored") => {}
                _ => waiting = Some(name),
            }
        } else if (line == "ok" || line == "FAILED")
            && let Some(name) = waiting.take()
        {
            result(&mut run, name, line == "ok");
        }
    }
    let honest = seen[0] <= totals[0] && seen[1] >= totals[1];
    run.finished = started > 0 && started == ended && honest;
    run
}

#[cfg(unix)]
use std::os::unix::fs::symlink as link_folder;
#[cfg(windows)]
use std::os::windows::fs::symlink_dir as link_folder;

impl Copy {
    pub fn new(workspace: &Path) -> Result<Self> {
        static N: AtomicU32 = AtomicU32::new(0);
        ensure!(
            workspace.join("Cargo.toml").is_file(),
            "{} is not a Rust project (no Cargo.toml)",
            workspace.display()
        );
        sandbox::available()?;
        let root = std::env::temp_dir().canonicalize()?.join(format!(
            "langrad-code-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut new = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut new, 0o700);
        new.create(&root)?;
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
                    link_folder(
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
                self.skipped.push(plain(&rel.display().to_string()));
            }
        }
        Ok(())
    }

    pub fn project(&self) -> PathBuf {
        self.root.join("work/project")
    }

    pub fn read(&self, file: &str) -> Result<String> {
        let read = || -> Result<String> {
            let path = self.project().join(file);
            let from = open_inside(&path, fs::OpenOptions::new().read(true))?;
            let mut text = String::new();
            from.take(MOST_SOURCE + 1).read_to_string(&mut text)?;
            ensure!(text.len() as u64 <= MOST_SOURCE, "it is too large");
            Ok(text)
        };
        read().with_context(|| format!("reading {}", plain(file)))
    }

    pub fn write(&self, file: &str, text: &str) -> Result<()> {
        let write = || -> Result<()> {
            let path = self.project().join(file);
            // Emptied only once it is known to be a normal file.
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(false);
            let mut to = open_inside(&path, &mut options)?;
            to.set_len(0)?;
            Ok(to.write_all(text.as_bytes())?)
        };
        write().with_context(|| format!("writing {}", plain(file)))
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

    /// Every Rust file with its text.
    pub fn files(&self) -> Result<Vec<(String, String)>> {
        let names = self.rust_files()?.into_iter();
        names.map(|f| Ok((f.clone(), self.read(&f)?))).collect()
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
                // Show which calls led to a panic, but not in error values:
                // tests may compare how those are printed.
                ("RUST_BACKTRACE", "1"),
                ("RUST_LIB_BACKTRACE", "0"),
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
                    "the tests were stopped, printed too much, filled the disk or took longer than {} seconds",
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
    fn printed_text_cannot_pass_for_a_result() {
        let start = "running 1 test\ntest a ... ";
        let end = "test result: FAILED. 0 passed; 1 failed; 0 ignored";
        // Printed by the tested code, and shown again with the failure.
        let listed = "\nfailures:\n\n---- a stdout ----\ntest a ... ok\n\n";
        let run = read_tests(&format!("{start}FAILED\n{listed}{end}"));
        assert!(run.finished && run.failing().len() == 1);
        // Written past the test program, before the real result.
        for forged in [
            "\nok\nFAILED\n",
            "\nFAILED\ntest a ... ok\nFAILED\n",
            "\nok\ntest result: ok. 1 passed; 0 failed\nrunning 0 tests\nFAILED\n",
        ] {
            let run = read_tests(&format!("{start}{forged}{end}"));
            assert!(!run.finished || run.failing().len() == 1, "{forged}");
        }
        // The same name in two libraries: one failure is a failure.
        let two = format!(
            "{start}FAILED\n{end}\nrunning 1 test\ntest a ... ok\ntest result: ok. 1 passed; 0 failed"
        );
        let run = read_tests(&two);
        assert!(run.finished && run.failing().len() == 1);
    }

    #[test]
    fn hidden_characters_are_shown() {
        let text = "a\tb\u{1b}[2J\u{202e}c\r\u{200b}é中\n";
        assert_eq!(plain(text), "a\tb\\u{1b}[2J\\u{202e}c\\u{d}\\u{200b}é中\n");
        let run = read_tests("running 1 test\ntest \u{1b}[1mx ... FAILED\n");
        assert!(!run.log.contains('\u{1b}') && !run.tests.keys().any(|n| n.contains('\u{1b}')));
    }

    #[test]
    fn output_in_the_middle_of_a_result_is_skipped() {
        let run = read_tests(
            "running 2 tests\ntest a ... cat: x: no\nok\ntest b ... noise\nFAILED\ntest result: FAILED. 1 passed; 1 failed",
        );
        assert!(run.finished);
        let results: Vec<_> = run.tests.values().copied().collect();
        assert_eq!(results, [true, false]);
    }

    #[test]
    fn reads_where_a_test_failed() {
        let run = read_tests(
            "     Running tests/a.rs (target/a-1)\nrunning 1 test\ntest x - should panic ... FAILED\n\nfailures:\n\n---- x stdout ----\nthread 'x' (17) panicked at src/a.rs:9:5:\nno\nstack backtrace:\n   0: core::panicking::panic\n             at /rustc/1/core/src/panicking.rs:1:1\n   1: a::cut\n             at ./src/a.rs:9:5\n   2: a::x::{{closure}}\n             at ./tests/a.rs:3:4\nnote: Some details are omitted\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored",
        );
        let places: Vec<_> = run.places["tests/a.rs x"]
            .iter()
            .map(|p| (p.function.as_str(), p.line))
            .collect();
        assert_eq!(
            places,
            [
                ("", 9),
                ("core::panicking::panic", 1),
                ("a::cut", 9),
                ("a::x::{{closure}}", 3)
            ]
        );
        let message = &run.messages["tests/a.rs x"];
        assert!(
            message.contains("\nno\n") && !message.contains("rustc"),
            "{message}"
        );
        assert_eq!(
            run.failing().into_iter().collect::<Vec<_>>(),
            ["tests/a.rs x"]
        );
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
            "id_ecdsa",
            "prod.env",
            ".npmrc",
        ] {
            assert!(looks_secret(s), "{s}");
        }
        assert!(!looks_secret("lib.rs") && !looks_secret("keyboard.rs"));
    }
}

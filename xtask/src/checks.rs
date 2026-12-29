//! The checks that run other programs.

use crate::{
    cargo::{self, Outcome},
    parts,
    report::Report,
    workflows,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Checks that need more than a computer with Rust, and run only when asked for.
#[derive(Clone, Copy, Default)]
pub struct Extra {
    model: bool,
    gpu: bool,
}

impl Extra {
    pub fn new(flags: &[&str]) -> Result<Self> {
        let mut e = Self::default();
        for f in flags {
            match *f {
                "--with-model" => e.model = true,
                "--with-gpu" => e.gpu = true,
                _ => bail!("unknown option {f}; there are --with-model and --with-gpu"),
            }
        }
        Ok(e)
    }

    /// What is missing to run a test that is normally left out.
    fn missing(self, reason: &str) -> Option<&'static str> {
        let (model, gpu) = (reason.contains("model"), reason.contains("graphics card"));
        if !model && !gpu {
            Some("it is always left out")
        } else if model && !self.model {
            Some("add --with-model")
        } else if gpu && !self.gpu {
            Some("add --with-gpu")
        } else {
            None
        }
    }
}

/// Runs the tests of packages, each package once.
struct Tests<'a> {
    root: &'a Path,
    extra: Extra,
    known: BTreeSet<String>,
    done: HashMap<String, Outcome>,
}

impl<'a> Tests<'a> {
    fn new(root: &'a Path, extra: Extra) -> Result<Self> {
        Ok(Self {
            root,
            extra,
            known: cargo::packages(root)?,
            done: HashMap::new(),
        })
    }

    fn run(&mut self, package: &str, r: &mut Report) -> Result<()> {
        if !self.known.contains(package) {
            r.skip(package, "not built here");
            return Ok(());
        }
        if !self.done.contains_key(package) {
            let mut o = cargo::test(self.root, package, &[])?;
            let mut left = Vec::new();
            for (name, reason) in std::mem::take(&mut o.ignored) {
                if let Some(missing) = self.extra.missing(&reason) {
                    left.push((name, format!("{reason}; {missing}")));
                    continue;
                }
                let more = ["--", "--ignored", "--exact", &name];
                let one = cargo::test(self.root, package, &more)?;
                if one.passed == 0 && one.failed.is_empty() {
                    o.failed.push(name);
                } else {
                    o.passed += one.passed;
                    o.failed.extend(one.failed);
                }
            }
            o.ignored = left;
            self.done.insert(package.into(), o);
        }
        judge(package, &self.done[package], r);
        Ok(())
    }
}

fn judge(package: &str, o: &Outcome, r: &mut Report) {
    let tests = format!("tests of {package}");
    if let Some(why) = &o.broken {
        r.fail(&tests, why);
    } else if !o.failed.is_empty() {
        r.fail(&tests, &o.failed.join(", "));
    } else if o.passed == 0 {
        r.skip(&tests, "there are none that run here");
    } else {
        r.pass(&tests, &format!("{} passed", o.passed));
    }
    for (name, reason) in &o.ignored {
        r.skip(&format!("{package}: {name}"), reason);
    }
}

pub fn learning(root: &Path, extra: Extra) -> Result<()> {
    let mut r = Report::default();
    let mut tests = Tests::new(root, extra)?;
    for package in ["engine", "learn", "eval"] {
        tests.run(package, &mut r)?;
    }
    if !cfg!(target_os = "macos") {
        r.skip(
            "repairs in the closed copy",
            "the sandbox exists only on macOS",
        );
    }
    r.skip(
        "does a real model get better",
        "it takes hours; the steps and the last result are in docs/learning-test.md",
    );
    r.finish()
}

struct Journey {
    name: &'static str,
    packages: &'static [&'static str],
    /// Steps that no test here covers.
    open: &'static [&'static str],
}

const JOURNEYS: &[Journey] = &[
    Journey {
        name: "Repair a bug, correct the worker, let it learn, undo",
        packages: &["code", "sandbox", "learn", "eval", "policy", "langrad"],
        open: &["the whole way with a real model and the network switched off"],
    },
    Journey {
        name: "A team of workers within a budget",
        packages: &["teams"],
        open: &["paying another worker"],
    },
    Journey {
        name: "Publish a worker and let someone else use it",
        packages: &[],
        open: &["publishing, licences and earnings"],
    },
    Journey {
        name: "A morning of daily work",
        packages: &["workspace"],
        open: &["a shared allowance for hosted use"],
    },
    Journey {
        name: "Watching while the computer is off",
        packages: &["chain"],
        open: &["watching from a server", "stopping it from a phone"],
    },
    Journey {
        name: "Work spread over several computers",
        packages: &[],
        open: &["computers of other people"],
    },
    Journey {
        name: "The same work on several devices, kept private",
        packages: &["sync", "relay", "ui"],
        open: &["real browsers and phones"],
    },
    Journey {
        name: "Using Langrad from other programs",
        packages: &[],
        open: &["the public interface and its libraries"],
    },
    Journey {
        name: "Payments from start to end",
        packages: &[],
        open: &["payments"],
    },
    Journey {
        name: "Damaged updates, broken installs and hostile files",
        packages: &["update", "xtask"],
        open: &["a really new computer with each system"],
    },
];

pub fn journeys(root: &Path, extra: Extra) -> Result<()> {
    let mut r = Report::default();
    let mut tests = Tests::new(root, extra)?;
    for j in JOURNEYS {
        println!("\n{}", j.name);
        for package in j.packages {
            tests.run(package, &mut r)?;
        }
        for step in j.open {
            r.skip(
                &format!("{}: {step}", j.name),
                "not built here, or no test for it",
            );
        }
    }
    r.finish()
}

pub fn economics(root: &Path) -> Result<()> {
    let mut r = Report::default();
    let mut tests = Tests::new(root, Extra::default())?;
    for package in ["ledger", "entitlements", "settlement"] {
        tests.run(package, &mut r)?;
    }
    r.finish()
}

/// What a program prints, or an error when it cannot run.
fn says(program: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> Result<String> {
    let program = program.as_ref();
    let out = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("{} is not installed", program.display()))?;
    ensure!(
        out.status.success(),
        "{} {}: {}",
        program.display(),
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Finds a program the way a terminal does.
fn which(name: &str) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.into()
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(&name))
        .find(|p| p.is_file())
}

pub fn doctor(root: &Path) -> Result<()> {
    let mut r = Report::default();
    r.add("Rust", rust(root));
    for tool in ["fmt", "clippy"] {
        r.add(
            &format!("cargo {tool}"),
            says("cargo", &[tool, "--version"]),
        );
    }
    r.add("git", says("git", &["--version"]));
    r.add(
        "the packages of this repository",
        cargo::packages(root).map(|p| format!("{}", p.len())),
    );
    r.add("all libraries, as in Cargo.lock", lock_fits(root));
    r.add(
        "ssh-keygen, for the install tests",
        which("ssh-keygen")
            .map(|p| p.display().to_string())
            .context("install OpenSSH"),
    );
    match python() {
        Some(p) => r.pass("Python, for the licence list", p),
        None => r.skip("Python, for the licence list", "it is not installed"),
    }
    if cfg!(target_os = "macos") {
        r.add(
            "tools for the Mac app",
            ["codesign", "sips", "iconutil", "hdiutil"]
                .iter()
                .find(|t| which(t).is_none())
                .map_or(Ok(String::new()), |t| {
                    Err(anyhow::anyhow!("{t} is missing"))
                }),
        );
    } else {
        r.skip("the Mac app", "it can only be made on a Mac");
        r.skip("the sandbox for repairs", "it exists only on macOS");
    }
    if cfg!(target_os = "linux") {
        r.add(
            "libraries for the window",
            says(
                "pkg-config",
                &["--modversion", "webkit2gtk-4.1", "gtk+-3.0"],
            )
            .map(|v| v.replace('\n', ", ")),
        );
    }
    let installed = says("rustup", &["target", "list", "--installed"]).unwrap_or_default();
    for (target, linker) in [
        ("x86_64-pc-windows-gnu", "x86_64-w64-mingw32-gcc"),
        ("x86_64-unknown-linux-gnu", "x86_64-linux-gnu-gcc"),
    ] {
        let name = format!("building for {target} on this computer");
        let own =
            target.starts_with(std::env::consts::ARCH) && target.contains(std::env::consts::OS);
        if own {
            continue;
        }
        if !installed.lines().any(|l| l == target) {
            r.skip(&name, "the Rust target is not installed");
        } else if which(linker).is_none() {
            r.skip(
                &name,
                &format!("{linker} is missing; the workflow for installers builds on that system"),
            );
        } else {
            r.pass(&name, linker);
        }
    }
    r.skip("graphics card", "`langrad doctor` tries it");
    r.finish()
}

fn python() -> Option<&'static str> {
    ["python3", "python"]
        .into_iter()
        .find(|p| says(p, &["--version"]).is_ok_and(|v| v.starts_with("Python 3")))
}

fn rust(root: &Path) -> Result<String> {
    let said = says("rustc", &["--version"])?;
    let numbers =
        |s: &str| -> Vec<u32> { s.split(['.', '-']).map_while(|n| n.parse().ok()).collect() };
    let have = said.split(' ').nth(1).context("rustc says no version")?;
    let text = fs::read_to_string(root.join("Cargo.toml"))?;
    let file: toml::Table = toml::from_str(&text)?;
    let need = file["workspace"]["package"]["rust-version"]
        .as_str()
        .context("Cargo.toml has no rust-version")?;
    ensure!(
        numbers(have) >= numbers(need),
        "Rust {need} or newer is needed, this is {have}; run: rustup update"
    );
    Ok(have.into())
}

fn lock_fits(root: &Path) -> Result<String> {
    let out = cargo::command(root)
        .args(["metadata", "--locked", "--offline", "--format-version", "1"])
        .output()?;
    let text = String::from_utf8_lossy(&out.stderr);
    ensure!(
        !text.contains("failed to download"),
        "some libraries were never downloaded, perhaps those of other systems; run: cargo fetch --locked"
    );
    ensure!(out.status.success(), "{}", text.trim());
    Ok(String::new())
}

fn licence_list(root: &Path) -> Result<String> {
    let python = python().context("Python 3 is needed for tools/rights.py")?;
    let out = Command::new(python)
        .current_dir(root)
        .args(["tools/rights.py", "--check"])
        .output()?;
    let text = String::from_utf8_lossy(&out.stderr);
    ensure!(
        out.status.success(),
        "{}",
        text.trim()
            .lines()
            .last()
            .unwrap_or("tools/rights.py failed")
    );
    Ok(String::new())
}

pub fn licences(root: &Path) -> Result<()> {
    let mut r = Report::default();
    r.add("licences in docs/rights.md", licence_list(root));
    r.finish()
}

/// What can be known before a release without making one.
pub fn release(root: &Path, all: bool) -> Result<()> {
    let mut r = Report::default();
    let version = parts::version(root);
    r.add("version", version.and_then(|v| new_version(root, &v)));
    r.add("everything is committed", committed(root));
    r.add("licences in docs/rights.md", licence_list(root));
    parts::check(root, &mut r);
    r.add("workflows", workflows::check(root));
    r.add("install scripts", crate::release::scripts_are_clean(root));
    r.add(
        "release key and address in the updater",
        crate::release::updater_is_set_up(),
    );
    r.add("unfinished code", unfinished(root));
    r.add("format", run(root, &["fmt", "--all", "--", "--check"]));
    let heavy: [&[&str]; 2] = [
        &[
            "clippy",
            "--locked",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
        &["test", "--locked", "--workspace"],
    ];
    for args in heavy {
        let name = format!("cargo {}", args.join(" "));
        if all {
            r.add(&name, run(root, args));
        } else {
            r.skip(&name, "add --all");
        }
    }
    for (name, reason) in [
        ("the workflows on GitHub", "only their text is checked here"),
        (
            "signed and notarised Mac app",
            "needs the Apple certificate of the owner",
        ),
        (
            "installing on a new Mac, Windows and Linux computer",
            "needs those computers",
        ),
        ("real models and graphics cards", "see test-local-learning"),
        ("payments", "not built here"),
        ("an independent security review", "a program cannot do it"),
    ] {
        r.skip(name, reason);
    }
    r.finish()
}

fn run(root: &Path, args: &[&str]) -> Result<String> {
    let status = cargo::command(root).args(args).status()?;
    ensure!(status.success(), "see above");
    Ok(String::new())
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").current_dir(root).args(args).output()?;
    ensure!(
        out.status.success(),
        "git: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).trim().into())
}

fn new_version(root: &Path, version: &str) -> Result<String> {
    crate::release::plain_version(version)?;
    let tag = git(root, &["tag", "--list", &format!("v{version}")])?;
    ensure!(
        tag.is_empty(),
        "v{version} exists already; raise the version in Cargo.toml"
    );
    Ok(version.into())
}

fn committed(root: &Path) -> Result<String> {
    let open = git(root, &["status", "--porcelain"])?;
    ensure!(
        open.is_empty(),
        "{} files are not committed",
        open.lines().count()
    );
    git(root, &["rev-parse", "--short", "HEAD"])
}

fn unfinished(root: &Path) -> Result<String> {
    let files = git(
        root,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "*.rs",
        ],
    )?;
    let marks = [concat!("todo", "!("), concat!("unimplemented", "!(")];
    let mut found = Vec::new();
    let mut seen = 0;
    for file in files.lines() {
        let Ok(text) = fs::read_to_string(root.join(file)) else {
            continue;
        };
        seen += 1;
        // Such words inside quotes belong to code that looks for them.
        let hit = text.lines().any(|l| {
            marks
                .iter()
                .any(|m| l.split('"').step_by(2).any(|part| part.contains(m)))
        });
        if hit {
            found.push(file);
        }
    }
    ensure!(found.is_empty(), "{}", found.join(", "));
    ensure!(seen > 0, "no Rust files were found");
    Ok(format!("none in {seen} files"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_out_tests_run_only_when_asked_for() {
        assert!(Extra::new(&["--with-everything"]).is_err());
        let none = Extra::default();
        let model = Extra::new(&["--with-model"]).unwrap();
        let both = Extra::new(&["--with-model", "--with-gpu"]).unwrap();
        let needs = "needs the installed qwen3-0.6b model and a graphics card";
        assert!(none.missing("needs the installed model").is_some());
        assert!(model.missing("needs the installed model").is_none());
        assert_eq!(model.missing(needs), Some("add --with-gpu"));
        assert!(both.missing(needs).is_none());
        assert!(both.missing("too slow").is_some());
    }

    #[test]
    fn packages_without_a_result_never_count_as_passed() {
        let mut r = Report::default();
        judge("empty", &Outcome::default(), &mut r);
        assert!(r.finish().is_err());
        for bad in [
            Outcome {
                passed: 3,
                failed: vec!["x".into()],
                ..Default::default()
            },
            Outcome {
                passed: 3,
                broken: Some("no".into()),
                ..Default::default()
            },
        ] {
            let mut r = Report::default();
            r.pass("something else", "");
            judge("bad", &bad, &mut r);
            assert!(r.finish().is_err());
        }
    }

    #[test]
    fn payments_are_not_reported_as_checked() {
        let known = cargo::packages(&crate::root()).unwrap();
        if !["ledger", "entitlements", "settlement"]
            .iter()
            .any(|p| known.contains(*p))
        {
            let e = economics(&crate::root()).unwrap_err().to_string();
            assert!(e.contains("nothing was checked"), "{e}");
        }
    }
}

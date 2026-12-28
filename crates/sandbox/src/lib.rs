//! Runs untrusted programs on macOS without network, without writing outside
//! one folder and without reading the user's files.

use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

const SANDBOX: &str = "/usr/bin/sandbox-exec";

const PROFILE: &str = r#"(version 1)
(allow default)
(deny network*)
(deny file-write*)
(allow file-write* (subpath (param "WORK")) (literal "/dev/null"))
(deny file-read-data (subpath "/Users") (subpath "/Volumes"))
(allow file-read-data (subpath (param "WORK")))
"#;

pub struct Job<'a> {
    /// The only folder the program may write to.
    pub work: &'a Path,
    /// Where it starts; usually inside `work`.
    pub folder: &'a Path,
    /// Folders it may read besides `work` and the system's own.
    pub readable: &'a [PathBuf],
    pub program: &'a Path,
    pub args: &'a [&'a str],
    pub env: &'a [(&'a str, &'a str)],
    pub may_fork: bool,
    /// Receives everything printed. Must be outside `work` if the program
    /// must not be able to change it.
    pub log: &'a Path,
    pub limit: Duration,
    /// Asked while it runs; `true` ends it early
    pub stop: &'a dyn Fn() -> bool,
    /// Largest file it may write, in megabytes.
    pub file_megabytes: u32,
}

pub fn available() -> Result<()> {
    ensure!(
        Path::new(SANDBOX).exists(),
        "no supported sandbox on this system; refusing to run untrusted code"
    );
    Ok(())
}

/// The folder of the user's normal Rust toolchain. Asked from the root folder,
/// so that settings inside an untrusted project cannot choose another program.
pub fn rust_folder() -> Result<PathBuf> {
    let ask = |rustc: &Path| {
        Command::new(rustc)
            .args(["--print", "sysroot"])
            .current_dir("/")
            .output()
    };
    // Programs opened from the Finder do not get the user's PATH.
    let mut places = vec![PathBuf::from("rustc")];
    places.extend(std::env::home_dir().map(|h| h.join(".cargo/bin/rustc")));
    places.extend(["/opt/homebrew/bin/rustc", "/usr/local/bin/rustc"].map(PathBuf::from));
    let out = places
        .iter()
        .find_map(|p| ask(p).ok())
        .context("Rust is needed for this; install it from https://rustup.rs")?;
    ensure!(out.status.success(), "rustc --print sysroot failed");
    Ok(PathBuf::from(String::from_utf8(out.stdout)?.trim()).canonicalize()?)
}

/// Process groups running now; `None` once everything was stopped.
static RUNNING: Mutex<Option<BTreeSet<u32>>> = Mutex::new(Some(BTreeSet::new()));

fn kill_group(id: u32) {
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{id}")])
        .stderr(Stdio::null())
        .status();
}

/// End every program started here, with all it started itself, and refuse to
/// start more.
pub fn stop_all() {
    let groups = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).take();
    groups.into_iter().flatten().for_each(kill_group);
}

/// Whether the program succeeded and what it printed. `None` means the time
/// limit was reached or it was stopped.
pub fn run(job: &Job) -> Result<Option<(bool, String)>> {
    available()?;
    let text =
        |p: &Path| -> Result<String> { Ok(p.to_str().context("path is not UTF-8")?.to_string()) };
    let mut rules = PROFILE.to_string();
    let mut params = vec!["-D".to_string(), format!("WORK={}", text(job.work)?)];
    for (i, p) in job.readable.iter().enumerate() {
        rules += &format!("(allow file-read-data (subpath (param \"READ{i}\")))\n");
        params.extend(["-D".into(), format!("READ{i}={}", text(p)?)]);
    }
    if !job.may_fork {
        rules += "(deny process-fork)";
    }
    let out = fs::File::create(job.log)?;
    // Limits: CPU seconds per process, and file size in 512-byte blocks.
    let limits = format!(
        "ulimit -t {} -f {} && exec \"$@\"",
        job.limit.as_secs().max(1) * 2,
        job.file_megabytes * 2048
    );
    // Held while starting, so a stop cannot miss a program that just began.
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let groups = running.as_mut().context("everything was stopped")?;
    let mut child = Command::new("/bin/sh")
        .args(["-c", &limits, "sh", SANDBOX])
        .args(&params)
        .args(["-p", &rules])
        .arg(job.program)
        .args(job.args)
        .current_dir(job.folder)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", job.work)
        .envs(job.env.iter().copied())
        .stdin(Stdio::null())
        .stderr(out.try_clone()?)
        .stdout(out)
        // Its own group, so that everything it started can be stopped with it.
        .process_group(0)
        .spawn()?;
    groups.insert(child.id());
    drop(running);
    let end = Instant::now() + job.limit;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s);
        }
        if Instant::now() > end || (job.stop)() {
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if job.may_fork || status.is_none() {
        kill_group(child.id());
    }
    if let Some(groups) = &mut *RUNNING.lock().unwrap_or_else(|e| e.into_inner()) {
        groups.remove(&child.id());
    }
    let Some(status) = status else {
        let _ = child.kill();
        child.wait()?;
        return Ok(None);
    };
    let printed = String::from_utf8_lossy(&fs::read(job.log)?).into_owned();
    if printed.starts_with("sandbox-exec: ") {
        bail!("the sandbox could not start: {}", printed.trim());
    }
    Ok(Some((status.success(), printed)))
}

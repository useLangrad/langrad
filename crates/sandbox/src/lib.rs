//! Runs untrusted programs on macOS without network, without writing outside
//! one folder, without reading the user's files and without reaching other
//! running programs.

mod strays;

use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    fs,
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
(deny file-read-data (subpath "/Users") (subpath "/Volumes")
    (subpath "/private/tmp") (subpath "/private/var/tmp") (subpath "/private/var/folders"))
(allow file-read-data (subpath (param "WORK")))
; System services act for whoever asks: one of them starts programs outside
; the sandbox. Only user names, notifications and logging are left.
(deny mach-lookup)
(allow mach-lookup
    (global-name "com.apple.system.opendirectoryd.libinfo")
    (global-name "com.apple.system.opendirectoryd.membership")
    (global-name "com.apple.system.notification_center")
    (global-name "com.apple.system.logger")
    (global-name "com.apple.logd"))
(deny lsopen)
(deny appleevent-send)
(deny job-creation)
; Other running programs can be neither ended nor looked at.
(deny signal)
(allow signal (target same-sandbox))
(deny process-info*)
(allow process-info* (target same-sandbox))
(deny sysctl-read (sysctl-name-prefix "kern.procargs"))
"#;

/// Printing more than this ends the program.
const MOST_PRINTED: u64 = 64_000_000;
/// The disk always keeps this many kilobytes free, or half of what was free.
const SPARE_DISK: u64 = 5_000_000;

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
        "repairing code needs the sandbox of macOS; without one, untrusted code is never run"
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

/// Process groups running now, with the folder each may write to; `None` once
/// everything was stopped.
static RUNNING: Mutex<Option<BTreeMap<u32, PathBuf>>> = Mutex::new(Some(BTreeMap::new()));

/// Free space in kilobytes. `None` if the system does not say.
fn free_disk(folder: &Path) -> Option<u64> {
    let out = Command::new("/bin/df")
        .arg("-Pk")
        .arg(folder)
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    text.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()
}

fn too_full(at_start: Option<u64>, now: Option<u64>) -> bool {
    matches!((at_start, now), (Some(s), Some(n)) if n < SPARE_DISK.min(s / 2))
}

fn kill_group(id: u32, work: &Path) {
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{id}")])
        .stderr(Stdio::null())
        .status();
    // A program can leave its group, but never its sandbox.
    strays::kill(work);
}

/// End every program started here, with all it started itself, and refuse to
/// start more.
pub fn stop_all() {
    let groups = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).take();
    for (id, work) in groups.into_iter().flatten() {
        kill_group(id, &work);
    }
}

/// Whether the program succeeded and what it printed. `None` means the time
/// limit was reached, it printed too much, the disk got full or it was stopped.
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
    // Limits: CPU seconds per process, and file size in 512-byte blocks. A
    // quarter of the processes the user may have is left for other programs.
    let limits = format!(
        "n=$(ulimit -u); [ \"$n\" = unlimited ] || ulimit -u $((n * 3 / 4)); \
         ulimit -t {} -f {} && exec \"$@\"",
        job.limit.as_secs().max(1) * 2,
        job.file_megabytes * 2048
    );
    let free = free_disk(job.work);
    // Held while starting, so a stop cannot miss a program that just began.
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let groups = running.as_mut().context("everything was stopped")?;
    let mut command = Command::new("/bin/sh");
    command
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
        .stdout(out);
    // Its own group, so that everything it started can be stopped with it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn()?;
    groups.insert(child.id(), job.work.to_path_buf());
    drop(running);
    let too_long = || fs::metadata(job.log).is_ok_and(|m| m.len() > MOST_PRINTED);
    let end = Instant::now() + job.limit;
    let mut looked = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s).filter(|_| !too_long());
        }
        if Instant::now() > end || (job.stop)() || too_long() {
            break None;
        }
        if looked.elapsed() > Duration::from_secs(1) {
            if too_full(free, free_disk(job.work)) {
                break None;
            }
            looked = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if job.may_fork || status.is_none() {
        kill_group(child.id(), job.work);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_disk_is_never_filled() {
        assert!(!too_full(Some(100_000_000), Some(50_000_000)));
        assert!(too_full(Some(100_000_000), Some(4_000_000)));
        // With little space at the start, half of it may be used.
        assert!(!too_full(Some(2_000_000), Some(1_500_000)));
        assert!(too_full(Some(2_000_000), Some(900_000)));
        assert!(!too_full(None, None));
        // Windows has no sandbox yet, and nothing is run there without one.
        #[cfg(unix)]
        assert!(free_disk(Path::new("/")).is_some());
    }
}

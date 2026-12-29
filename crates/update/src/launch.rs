//! Starts the right version. Every Langrad with a window runs this first. When
//! the version to use is another one it hands over and, if that one is new,
//! stays until it has reported that it works.

use crate::{Next, Trial, Updater, installed_in, no_console, private_folder};
use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{OnceLock, mpsc},
    time::{Duration, Instant},
};

/// Given to a version that is started by another one.
pub const STARTED: &str = "--started";
/// Start in the menu bar, without a window.
pub const HIDDEN: &str = "--hidden";
/// Wait until the Langrad that asked for this start has ended.
pub const AGAIN: &str = "--again";
/// Where an installed version finds the Langrad that was put there by hand.
const BASE: &str = "LANGRAD_BASE";

const SHOW: &str = "window.show";

pub enum Launch {
    /// This program shows the window. Only one does at a time: the file has to
    /// be kept until it ends.
    Here(File),
    /// Another program shows it.
    Elsewhere,
}

/// This program, without links. An update changes where the link `current`
/// leads, so the answer is kept from the first call.
pub fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let path = std::env::current_exe().unwrap_or_default();
        path.canonicalize().unwrap_or(path)
    })
}

/// The path that starts Langrad whatever version is in use, for starting at
/// login.
pub fn lasting_program() -> PathBuf {
    if let Some(base) = std::env::var_os(BASE).or_else(app_image) {
        return base.into();
    }
    lasting(program())
}

/// The same for `langrad` itself, whoever started it.
pub fn lasting_command() -> PathBuf {
    lasting(program())
}

/// `versions/1.2.3/files/x` is erased some updates later; `current/x` is not.
fn lasting(own: &Path) -> PathBuf {
    let found = || {
        let root = installed_in(own)?;
        let mut parts = own.strip_prefix(root.join("versions")).ok()?.components();
        // The version and `files`
        parts.nth(1)?;
        Some(root.join("current").join(parts.as_path()))
    };
    found().unwrap_or_else(|| own.to_path_buf())
}

/// An AppImage unpacks itself to a folder that is gone when it ends, so the
/// file itself has to be started. The system puts its path here.
fn app_image() -> Option<OsString> {
    if cfg!(target_os = "linux") {
        std::env::var_os("APPIMAGE")
    } else {
        None
    }
}

/// The program with the window inside the files of a release.
pub fn window_program(files: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        files.join("Langrad.app/Contents/MacOS/langrad-window")
    } else if cfg!(windows) {
        files.join("langrad-window.exe")
    } else {
        files.join("langrad-window")
    }
}

/// The program that does the work, next to the one with the window.
pub fn engine_program(window: &Path) -> PathBuf {
    window.with_file_name(if cfg!(windows) {
        "langrad.exe"
    } else {
        "langrad"
    })
}

pub(crate) fn lock(path: &Path, wait: Duration) -> Result<Option<File>> {
    let file = File::create(path).with_context(|| format!("opening {}", path.display()))?;
    let end = Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
            Err(fs::TryLockError::WouldBlock) if Instant::now() >= end => return Ok(None),
            Err(fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Held by the one program that shows the window.
pub fn window_lock(home: &Path, wait: Duration) -> Result<Option<File>> {
    private_folder(home)?;
    lock(&home.join("window.lock"), wait)
}

/// Ask the Langrad that is already open to show itself.
fn ask_to_show(home: &Path) -> Result<()> {
    Ok(fs::write(home.join(SHOW), "")?)
}

/// Whether another start asked for the window since the last call.
pub fn asked_to_show(home: &Path) -> bool {
    fs::remove_file(home.join(SHOW)).is_ok()
}

/// How long each step may take.
pub struct Patience {
    /// Until the Langrad that asked for this start has ended
    pub again: Duration,
    /// Until a new version reports that it works
    pub trial: Duration,
    /// Until a version that worked before shows its window
    pub start: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            again: Duration::from_secs(30),
            trial: Duration::from_secs(90),
            start: Duration::from_secs(20),
        }
    }
}

/// Start the version to use, or say that this program is the one.
pub fn launch(
    home: &Path,
    updater: Option<&Updater>,
    options: &[String],
    patience: &Patience,
    now: fn() -> i64,
) -> Result<Launch> {
    let own = program();
    private_folder(home)?;
    let has = |option: &str| options.iter().any(|o| o == option);
    let wait = if has(AGAIN) {
        patience.again
    } else {
        Duration::ZERO
    };
    // Held while a new version is on trial, so that a second start cannot take
    // the silence for a failure.
    let Some(_starting) = lock(&home.join("starting.lock"), wait)? else {
        ask_to_show(home)?;
        return Ok(Launch::Elsewhere);
    };
    let Some(window) = window_lock(home, wait)? else {
        ask_to_show(home)?;
        return Ok(Launch::Elsewhere);
    };
    asked_to_show(home);
    let Some(updater) = updater else {
        return Ok(Launch::Here(window));
    };
    let mut window = Some(window);
    loop {
        let (version, files, trial) = match updater.next(now())? {
            Next::Own => {
                let own = match window.take() {
                    Some(w) => Some(w),
                    None => window_lock(home, patience.again)?,
                };
                return Ok(own.map_or(Launch::Elsewhere, Launch::Here));
            }
            Next::Release {
                version,
                files,
                trial,
            } => (version, files, trial),
        };
        // The other version takes it over.
        drop(window.take());
        let mut command = Command::new(window_program(&files));
        command
            .arg(STARTED)
            .args(options.iter().filter(|o| *o == HIDDEN))
            .env("LANGRAD_HOME", std::path::absolute(home)?)
            .env_remove(BASE)
            .stdin(Stdio::null());
        if !updater.inside {
            command.env(BASE, own);
        }
        let failed = match command.spawn() {
            Err(e) => Some(format!("could not be started ({e})")),
            Ok(mut child) => watch(home, updater, &version, trial, &mut child, patience)?,
        };
        let Some(why) = failed else {
            return Ok(Launch::Elsewhere);
        };
        let _one = updater.lock()?;
        if !updater.give_up(&version, &why, now())? {
            // Nothing else is left, but this program does run.
            let own = window_lock(home, patience.again)?;
            return Ok(own.map_or(Launch::Elsewhere, Launch::Here));
        }
    }
}

/// Wait until the version is in use. Returns why it is not.
fn watch(
    home: &Path,
    updater: &Updater,
    version: &semver::Version,
    trial: bool,
    child: &mut Child,
    patience: &Patience,
) -> Result<Option<String>> {
    let limit = if trial {
        patience.trial
    } else {
        patience.start
    };
    let end = Instant::now() + limit;
    loop {
        let ended = child.try_wait()?;
        let works = updater
            .state()?
            .is_none_or(|s| s.current.as_ref() != Some(version) || s.trial == Trial::Passed);
        if trial && works {
            return Ok(None);
        }
        if let Some(status) = ended {
            if !status.success() {
                return Ok(Some("ended with an error when it started".into()));
            }
            if trial {
                // Closed by the user before it was ready: try again next time.
                updater.set_trial(version, Trial::New)?;
            }
            return Ok(None);
        }
        if !trial && window_lock(home, Duration::ZERO)?.is_none() {
            return Ok(None);
        }
        if Instant::now() >= end {
            if !trial {
                return Ok(None);
            }
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Some("did not report that it works".into()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Start again, for a change of version. The caller has to end right after.
/// The version that is running now watches over the new one.
pub fn again(hidden: bool) -> Result<()> {
    let start = std::env::var_os(BASE)
        .or_else(app_image)
        .map_or_else(|| program().to_path_buf(), PathBuf::from);
    Command::new(&start)
        .arg(AGAIN)
        .args(hidden.then_some(HIDDEN))
        .stdin(Stdio::null())
        .spawn()
        .with_context(|| format!("starting {}", start.display()))?;
    Ok(())
}

/// Read one line, but not longer than `wait`.
fn first_line(from: impl Read + Send + 'static, wait: Duration) -> Result<String> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut line = String::new();
        let read = (&mut from).take(100_000).read_line(&mut line);
        let _ = send.send(read.map(|_| line));
        // Keep reading, or the program could not write any more.
        let _ = std::io::copy(&mut from, &mut std::io::sink());
    });
    match receive.recv_timeout(wait) {
        Ok(line) => Ok(line?),
        Err(_) => bail!("no answer after {} seconds", wait.as_secs()),
    }
}

/// The address in the first line that `langrad app` prints.
pub fn address(line: &str) -> Option<&str> {
    line.split_whitespace()
        .find(|w| w.starts_with("http://127.0.0.1:"))
}

/// The check before a release is used: both programs in it run and have the
/// right version, and the page opens. `scratch` is an empty folder that takes
/// the place of the user's data.
pub fn starts(files: &Path, version: &str, scratch: &Path, wait: Duration) -> Result<()> {
    private_folder(scratch)?;
    ensure!(
        fs::read_dir(scratch)?.next().is_none(),
        "the check needs an empty folder"
    );
    let window = window_program(files);
    let engine = engine_program(&window);
    for program in [&window, &engine] {
        let name = program.file_stem().unwrap_or_default().to_string_lossy();
        let mut child = Running::new(quiet(program, scratch).arg("--version"))
            .with_context(|| format!("starting {name}"))?;
        let line = first_line(child.0.stdout.take().context("no output")?, wait)
            .with_context(|| format!("asking {name} for its version"))?;
        ensure!(
            line.trim() == format!("{name} {version}"),
            "{name} says that it is {:?}, not version {version}",
            line.trim()
        );
    }
    let mut child = Running::new(quiet(&engine, scratch).args([
        "app",
        "--no-open",
        "--until-closed",
        "--port",
        "0",
    ]))?;
    let line = first_line(child.0.stdout.take().context("no output")?, wait)?;
    let url = address(&line).context("it does not open its page")?;
    let page = url.split('#').next().unwrap_or_default();
    ureq::get(page)
        .config()
        .timeout_global(Some(wait))
        .build()
        .call()
        .context("its page does not answer")?;
    Ok(())
}

fn quiet(program: &Path, scratch: &Path) -> Command {
    let mut c = Command::new(program);
    c.env("LANGRAD_HOME", scratch)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    no_console(&mut c);
    c
}

/// Ends the program when it is no longer needed. Closing its input asks it to
/// clean up first.
struct Running(Child);

impl Running {
    fn new(command: &mut Command) -> Result<Self> {
        Ok(Self(command.spawn()?))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        for _ in 0..50 {
            if !matches!(self.0.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(all(test, unix))]
#[path = "launch_tests.rs"]
mod tests;

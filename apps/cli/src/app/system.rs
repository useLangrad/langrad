//! What the page shows and changes about Langrad on this computer: device,
//! settings, night learning while the app is open, updates and recovery.

use crate::{conditions, night};
use anyhow::{Context, Result, anyhow, bail, ensure};
use code::change::{Changes, State};
use engine::{Device, store::Store as Models};
use learn::{Corrections, chats::Chats, versions::Workers};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};
use update::{
    Offer, Updater,
    data::{self, Health, Report, Store},
    launch, local_time, login, no_console,
    place::Place,
    write_private,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const SETTINGS: &str = "app.json";
const NIGHTS: &str = "nights.json";
const TOLD: &str = "told.json";
const PAUSED: &str = "paused";
/// Set by the window: the program to start at login.
const START: &str = "LANGRAD_START";

/// Every database in the folder of Langrad. A new one belongs in this list, or
/// it is not copied before updates.
const STORES: &[Store] = &[
    Store {
        name: "chats.db",
        what: "saved chats and notes",
        guarded: false,
        open: |h| Chats::open(h).map(drop),
    },
    Store {
        name: "corrections.db",
        what: "your corrections",
        guarded: false,
        open: |h| Corrections::open(h).map(drop),
    },
    Store {
        name: "workers.db",
        what: "workers and the versions they learned",
        guarded: false,
        open: |h| Workers::open(h).map(drop),
    },
    Store {
        name: "activity.db",
        what: "the record of what workers did",
        guarded: false,
        open: |h| policy::activity(h, 1).map(drop),
    },
    Store {
        name: "watch.db",
        what: "watched addresses",
        guarded: false,
        open: |h| chain::Watch::open(h).map(drop),
    },
    Store {
        name: "projects.db",
        what: "projects with their notes, files and tasks",
        guarded: false,
        open: |h| workspace::Projects::open(h, 0).map(drop),
    },
    Store {
        name: "teams.db",
        what: "what teams of workers did",
        guarded: false,
        open: |h| teams::store::Store::open(h).map(drop),
    },
    Store {
        name: "devices.db",
        what: "paired browsers and what they may do",
        guarded: true,
        open: |h| sync::Devices::open(h).map(drop),
    },
    Store {
        name: "gateway.db",
        what: "keys for the API on this computer",
        guarded: true,
        open: |h| Ok(gateway::Store::open(h).map(drop)?),
    },
    Store {
        name: "automate.db",
        what: "automations and their connections",
        guarded: true,
        open: |h| automate::Automations::open(h).map(drop),
    },
    Store {
        name: "vault.db",
        what: "the settings and the key of the backup",
        guarded: true,
        open: |h| vault::open_store(h),
    },
];

/// Call before anything opens a database.
pub fn prepare(home: &Path, check: bool) -> Result<Report> {
    let now = learn::now()?;
    if let Ok(updater) = Updater::new(home, VERSION) {
        updater.settle(now)?;
    }
    let mut report = data::prepare(home, VERSION, &build(), STORES, check, now)?;
    if usable(&report).is_ok() {
        let ended = end_old_rights(home, &report.databases, now)?;
        if !ended.is_empty() {
            report.note = format!(
                "{ended}{}{}",
                if report.note.is_empty() { "" } else { " " },
                report.note
            );
        }
    }
    Ok(report)
}

/// After an older copy was put back: what was revoked since must not work
/// again, so every key and permission in it ends. Returns what the user has to
/// be told. `damaged` cannot be opened, so nothing in them is valid.
fn end_old_rights(home: &Path, damaged: &[String], now: i64) -> Result<String> {
    let restored = data::restored(home)?;
    let mut told = Vec::new();
    for name in restored.iter().filter(|n| !damaged.contains(n)) {
        match name.as_str() {
            "devices.db" => {
                sync::Devices::open(home)?.revoke_all(now)?;
                told.push("pair your browsers again");
            }
            "gateway.db" => {
                gateway::Store::open(home)?.after_restore(now)?;
                told.push("make new API keys");
            }
            "automate.db" => {
                automate::Automations::open(home)?.after_restore(now)?;
                told.push("switch your automations and their connections on again");
            }
            _ => {}
        }
    }
    if restored.iter().all(|n| !damaged.contains(n)) && !restored.is_empty() {
        data::restored_seen(home)?;
    }
    if told.is_empty() {
        return Ok(String::new());
    }
    Ok(format!(
        "Older data was put back, so keys and permissions in it were ended for safety. Please {}.",
        told.join(", ")
    ))
}

/// For commands: an error that says what to do if the databases cannot be
/// used by this version.
pub fn ensure_ready(home: &Path) -> Result<()> {
    let report = prepare(home, false)?;
    usable(&report)?;
    if !report.note.is_empty() {
        eprintln!("{}", report.note);
    }
    Ok(())
}

fn usable(report: &Report) -> Result<()> {
    match report.state {
        Health::Newer | Health::Failed => bail!("{}", report.note),
        Health::Ready | Health::Damaged => Ok(()),
    }
}

/// Tells builds of the same version apart.
fn build() -> String {
    let about = || {
        let m = fs::metadata(std::env::current_exe().ok()?).ok()?;
        let changed = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH);
        Some(format!("{}-{}", m.len(), changed.ok()?.as_secs()))
    };
    about().unwrap_or_default()
}

/// Whether the user paused all work. Running work looks at this as well.
pub fn paused(home: &Path) -> bool {
    home.join(PAUSED).exists()
}

/// End this program when the one that started it closes its input or ends.
pub fn end_with_input(clean_up: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        clean_up();
        sandbox::stop_all();
        connect::stop_all();
        code::project::remove_copies();
        std::process::exit(0);
    });
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    keep_running: bool,
    notify_reports: bool,
    notify_approvals: bool,
    device: String,
    idle_minutes: u64,
    on_battery: bool,
    check_updates: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            keep_running: false,
            notify_reports: true,
            notify_approvals: true,
            device: "auto".into(),
            idle_minutes: 10,
            on_battery: false,
            check_updates: false,
        }
    }
}

impl Settings {
    fn check(&self) -> Result<()> {
        self.device.parse::<Device>().map_err(|e| anyhow!(e))?;
        ensure!(
            self.idle_minutes <= 240,
            "choose between 0 and 240 minutes without use"
        );
        Ok(())
    }
}

/// The device the user chose in the settings.
pub fn device(home: &Path) -> Device {
    let chosen = load::<Settings>(&home.join(SETTINGS)).unwrap_or_default();
    chosen.device.parse().unwrap_or(Device::Auto)
}

/// Minutes of the day, written as 01:30
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(try_from = "String", into = "String")]
struct Clock(u32);

impl TryFrom<String> for Clock {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        let read = || {
            let (h, m) = s.split_once(':')?;
            let plain = |t: &str| t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit());
            if !plain(h) || !plain(m) {
                return None;
            }
            let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
            (h < 24 && m < 60).then_some(Self(h * 60 + m))
        };
        read().ok_or_else(|| "give a time such as 01:30".into())
    }
}

impl From<Clock> for String {
    fn from(c: Clock) -> Self {
        format!("{:02}:{:02}", c.0 / 60, c.0 % 60)
    }
}

const DAY: u32 = 24 * 60;

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Plan {
    on: bool,
    at: Clock,
    until: Clock,
    #[serde(default)]
    last: Option<Last>,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            on: false,
            at: Clock(60),
            until: Clock(7 * 60),
            last: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Last {
    /// The day on which that night began
    night: i64,
    at: i64,
    /// started, done or failed
    result: String,
    note: String,
    starts: u32,
}

/// Starts after the app was closed in the middle of a night
const MOST_STARTS: u32 = 3;

impl Plan {
    fn minutes(&self) -> u32 {
        match (self.until.0 + DAY - self.at.0) % DAY {
            0 => DAY,
            n => n,
        }
    }

    /// The day on which the newest night began. Nights have its name.
    fn began(&self, day: i64, minute: u32) -> i64 {
        if minute < self.at.0 { day - 1 } else { day }
    }

    /// The night that is going on.
    fn night(&self, day: i64, minute: u32) -> Option<i64> {
        let since = (minute + DAY - self.at.0) % DAY;
        (since < self.minutes()).then(|| self.began(day, minute))
    }

    /// The night whose work has to start now.
    fn due(&self, day: i64, minute: u32) -> Option<i64> {
        let night = self.night(day, minute).filter(|_| self.on)?;
        match &self.last {
            // The clock can go back; a night is never done twice.
            Some(l) if l.night > night => None,
            Some(l) if l.night == night => {
                (l.result == "started" && l.starts < MOST_STARTS).then_some(night)
            }
            _ => Some(night),
        }
    }

    /// Seconds from now to the next start, not counting a change of the clock.
    fn next(&self, day: i64, minute: u32) -> Option<i64> {
        if !self.on {
            return None;
        }
        if self.due(day, minute).is_some() {
            return Some(0);
        }
        Some(i64::from((self.at.0 + DAY - minute - 1) % DAY + 1) * 60)
    }
}

type Plans = BTreeMap<String, Plan>;

struct Running {
    worker: String,
    since: i64,
    child: Child,
    log: PathBuf,
    /// Where the lines of this run begin
    from: u64,
}

impl Running {
    /// What this run wrote last.
    fn tail(&self) -> String {
        let read = || -> std::io::Result<Vec<u8>> {
            let mut file = File::open(&self.log)?;
            let end = file.metadata()?.len();
            file.seek(SeekFrom::Start(self.from.max(end.saturating_sub(4000))))?;
            let mut out = Vec::new();
            file.take(4000).read_to_end(&mut out)?;
            Ok(out)
        };
        String::from_utf8_lossy(&read().unwrap_or_default()).into_owned()
    }

    fn waits_for(&self) -> Option<String> {
        let tail = self.tail();
        let line = tail.lines().rfind(|l| !l.trim().is_empty())?;
        let reason = line
            .strip_prefix("waiting: ")
            .or_else(|| line.strip_prefix("paused: "))?;
        Some(reason.to_string())
    }

    /// Closing its input asks it to end and to clean up.
    fn end(mut self) {
        drop(self.child.stdin.take());
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Serialize, Clone)]
struct Job {
    version: String,
    /// downloading, checking, ready or failed
    step: &'static str,
    percent: u64,
    error: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct Told {
    /// The newest report of each worker
    reports: BTreeMap<String, i64>,
    /// The newest change that waited for a yes
    change: u32,
    update: String,
}

/// What `System` needs from the rest of the app.
pub struct Hooks {
    /// End answers, repairs and downloads that are going on.
    pub stop: Box<dyn Fn() + Send + Sync>,
    pub busy: Box<dyn Fn() -> bool + Send + Sync>,
    /// Free the memory of the loaded model before a night. False if it is in
    /// use.
    pub make_room: Box<dyn Fn() -> bool + Send + Sync>,
}

pub struct System {
    home: PathBuf,
    /// This program; it is started again for the work of a night.
    program: PathBuf,
    /// The window started this program and reads what it writes.
    window: bool,
    /// Where the system looks for programs to start at login
    logins: Result<PathBuf, String>,
    start: Option<PathBuf>,
    data: Mutex<Report>,
    offer: Mutex<Option<Offer>>,
    job: Arc<Mutex<Option<Job>>>,
    night: Mutex<Option<Running>>,
    /// Held by the one open Langrad that starts the nights
    turn: Mutex<Option<File>>,
    state: Mutex<&'static str>,
    readings: Mutex<Option<(Instant, conditions::Readings, Option<u64>)>>,
}

fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn load<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match fs::read(path) {
        Ok(raw) => {
            serde_json::from_slice(&raw).with_context(|| format!("reading {}", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    write_private(path, &serde_json::to_vec_pretty(value)?)
}

fn text<'a>(v: &'a Value, name: &str) -> Result<&'a str> {
    v[name]
        .as_str()
        .with_context(|| format!("{name} is missing"))
}

fn yes_or_no(v: &Value, name: &str) -> Result<bool> {
    v[name]
        .as_bool()
        .with_context(|| format!("{name} must be true or false"))
}

/// The commands this file answers. They work even if the databases do not.
const COMMANDS: [&str; 22] = [
    "system",
    "pause",
    "resume",
    "stop-all",
    "settings",
    "settings-save",
    "login-set",
    "schedule",
    "schedule-set",
    "schedule-now",
    "schedule-cancel",
    "updates",
    "update-check",
    "update-install",
    "update-restart",
    "update-back",
    "recovery",
    "recovery-copy",
    "recovery-restore",
    "recovery-fresh",
    "recovery-forget",
    "window-state",
];

impl System {
    /// Updates the databases if this version is new here. That does not fail
    /// when they cannot be used: the page then shows what to do.
    pub fn open(home: &Path, window: bool) -> Result<Self> {
        let home = std::path::absolute(home)?;
        let data = prepare(&home, true).unwrap_or_else(|e| Report {
            state: Health::Failed,
            note: format!("Your data could not be opened: {e:#}"),
            databases: vec![],
        });
        // The window reports for itself, when it has shown the page.
        if !window
            && data.state != Health::Failed
            && let Ok(updater) = Updater::new(&home, VERSION)
        {
            updater.works()?;
        }
        Ok(Self {
            program: std::env::current_exe()?,
            window,
            logins: login::folder().map_err(|e| e.to_string()),
            start: std::env::var_os(START)
                .filter(|_| window)
                .map(PathBuf::from),
            data: Mutex::new(data),
            offer: Mutex::new(None),
            job: Arc::new(Mutex::new(None)),
            night: Mutex::new(None),
            turn: Mutex::new(None),
            state: Mutex::new("ready"),
            readings: Mutex::new(None),
            home,
        })
    }

    /// None if the command belongs to another part of the app.
    pub fn command(&self, name: &str, v: &Value) -> Option<Result<Value>> {
        COMMANDS.contains(&name).then(|| self.answer(name, v))
    }

    /// Call before every command that `command` does not answer.
    pub fn may_open_data(&self) -> Result<()> {
        usable(&hold(&self.data))
    }

    /// Call before starting an answer, a repair or a download.
    pub fn may_work(&self) -> Result<()> {
        self.may_open_data()?;
        ensure!(
            !paused(&self.home),
            "All work is paused. Choose Resume work first"
        );
        Ok(())
    }

    fn answer(&self, name: &str, v: &Value) -> Result<Value> {
        let now = learn::now()?;
        match name {
            "system" => self.about(),
            "pause" => {
                write_private(&self.home.join(PAUSED), b"")?;
                self.show_state("paused");
                Ok(json!({"state": "paused"}))
            }
            "resume" => {
                match fs::remove_file(self.home.join(PAUSED)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
                self.show_state("ready");
                Ok(json!({"state": "ready"}))
            }
            "stop-all" => {
                let mut stop = Command::new(&self.program);
                stop.arg("stop")
                    .env("LANGRAD_HOME", &self.home)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                no_console(&mut stop).spawn()?;
                Ok(json!({}))
            }
            "window-state" => {
                Ok(json!({"state": *hold(&self.state), "data": hold(&self.data).state}))
            }
            "settings" => self.settings(),
            "settings-save" => self.save_settings(v),
            "login-set" => {
                let on = yes_or_no(v, "on")?;
                let start = self.start.as_deref();
                if let Some(problem) = login::problem(start) {
                    bail!("{problem}");
                }
                login::set(self.logins()?, start.context("no window")?, on)?;
                self.settings()
            }
            "schedule" => self.schedule(now),
            "schedule-set" => self.set_schedule(v, now),
            "schedule-now" => {
                let worker = text(v, "worker")?;
                Workers::open(&self.home)?.model(worker)?;
                self.may_work()?;
                ensure!(
                    hold(&self.turn).is_some(),
                    "another open Langrad takes care of the nights; start it there"
                );
                ensure!(
                    hold(&self.night).is_none(),
                    "a worker is learning already; wait or end that first"
                );
                let plans: Plans = load(&self.home.join(NIGHTS))?;
                let (day, minute) = local_time(now);
                let night = plans
                    .get(worker)
                    .cloned()
                    .unwrap_or_default()
                    .began(day, minute);
                self.start_night(worker, night, now)?;
                self.schedule(now)
            }
            "schedule-cancel" => {
                let running = hold(&self.night).take();
                let running = running.context("no worker is learning right now")?;
                let (worker, note) = (running.worker.clone(), "ended by you");
                running.end();
                self.note_night(&worker, "done", note, now)?;
                self.schedule(now)
            }
            "updates" => self.updates(),
            "update-check" => {
                let address = Updater::address()?;
                *hold(&self.offer) = self.look_for_update(address)?;
                self.updates()
            }
            "update-install" => self.install(text(v, "approval")?, now),
            "update-restart" => {
                let state = Updater::new(&self.home, VERSION)?.state()?;
                ensure!(
                    state.is_some_and(|s| s.current.is_some_and(|c| c.to_string() != VERSION)),
                    "no other version is installed"
                );
                self.restart()
            }
            "update-back" => {
                let updater = Updater::new(&self.home, VERSION)?;
                let (_, approval) = self
                    .way_back(&updater)?
                    .context("there is no earlier version to go back to")?;
                ensure!(
                    text(v, "approval")? == approval,
                    "not approved: the versions have changed since; look again"
                );
                self.end_night();
                updater.go_back(now)?;
                self.restart()
            }
            "recovery" => self.recovery(),
            _ => {
                ensure!(
                    hold(&self.night).is_none(),
                    "a worker is learning right now; end that first"
                );
                match name {
                    "recovery-copy" => {
                        data::copy_now(&self.home, VERSION, STORES, now)?;
                    }
                    "recovery-restore" => data::restore(
                        &self.home,
                        text(v, "copy")?,
                        text(v, "approval")?,
                        v["database"].as_str(),
                        VERSION,
                        STORES,
                        now,
                    )?,
                    "recovery-fresh" => {
                        let name = text(v, "database")?;
                        ensure!(
                            text(v, "approval")? == name,
                            "not approved: give the name of the database to start it empty"
                        );
                        data::start_empty(&self.home, name, VERSION, STORES, now)?;
                    }
                    "recovery-forget" => data::forget(&self.home, text(v, "copy")?)?,
                    _ => bail!("not found"),
                }
                *hold(&self.data) = prepare(&self.home, true)?;
                self.recovery()
            }
        }
    }

    // ---- Computer

    fn readings(&self) -> (conditions::Readings, Option<u64>) {
        let mut last = hold(&self.readings);
        match &*last {
            Some((at, r, memory)) if at.elapsed() < Duration::from_secs(5) => (r.clone(), *memory),
            _ => {
                let (r, memory) = (conditions::read(&self.home), memory_used());
                *last = Some((Instant::now(), r.clone(), memory));
                (r, memory)
            }
        }
    }

    fn about(&self) -> Result<Value> {
        let (r, memory_used) = self.readings();
        let (chip, memory) = computer();
        Ok(json!({
            "version": VERSION, "platform": update::platform(), "window": self.window,
            "state": *hold(&self.state),
            "device": {"os": std::env::consts::OS, "arch": std::env::consts::ARCH, "chip": chip,
                       "memory": memory,
                       "cores": std::thread::available_parallelism().ok().map(|n| n.get()),
                       "using": load::<Settings>(&self.home.join(SETTINGS))?.device},
            "now": {"memory_used": memory_used, "disk_free": r.free_bytes,
                    "plugged_in": r.plugged_in, "idle_seconds": r.idle_seconds, "hot": r.hot},
            "sandbox": sandbox::available().is_ok(),
            "models": Models::new(&self.home).list()?.len(),
            "data": *hold(&self.data),
        }))
    }

    /// One JSON object in each line. The window reads them.
    fn tell(&self, message: &Value) {
        if self.window {
            let mut out = std::io::stdout().lock();
            // An error means that the window is gone, and this program ends.
            let _ = writeln!(out, "{message}").and_then(|()| out.flush());
        }
    }

    fn show_state(&self, state: &'static str) {
        let mut shown = hold(&self.state);
        if *shown != state {
            *shown = state;
            self.tell(&json!({"state": state}));
        }
    }

    fn restart(&self) -> Result<Value> {
        ensure!(
            self.window,
            "Close Langrad in the terminal and start it again to use the other version"
        );
        self.tell(&json!({"restart": true}));
        Ok(json!({}))
    }

    // ---- Settings

    fn logins(&self) -> Result<&Path> {
        self.logins.as_deref().map_err(|e| anyhow!("{e}"))
    }

    fn settings(&self) -> Result<Value> {
        let mut all = serde_json::to_value(load::<Settings>(&self.home.join(SETTINGS))?)?;
        let start = self.start.as_deref();
        let why = login::problem(start);
        let on = match start {
            Some(start) if why.is_none() => login::is_on(self.logins()?, start)?,
            _ => false,
        };
        all["login"] = json!({"possible": why.is_none(), "on": on, "why": why});
        Ok(all)
    }

    fn save_settings(&self, v: &Value) -> Result<Value> {
        // Two pages can save at once.
        let _one = hold(&self.data);
        let path = self.home.join(SETTINGS);
        // A damaged file must not lock the user out of the settings.
        let mut all = serde_json::to_value(load::<Settings>(&path).unwrap_or_default())?;
        for (name, value) in v.as_object().context("settings are missing")? {
            all[name] = value.clone();
        }
        let new: Settings = serde_json::from_value(all).context("these settings are not right")?;
        new.check()?;
        save(&path, &new)?;
        self.tell(&json!({"settings": new}));
        self.settings()
    }

    // ---- Nights

    /// Change the plans in one step. The lock is that of the running night,
    /// so that no plan is changed while a night starts or ends.
    fn plans<T>(&self, change: impl FnOnce(&mut Plans) -> Result<T>) -> Result<T> {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = hold(&ONE);
        let path = self.home.join(NIGHTS);
        let mut plans: Plans = load(&path)?;
        let out = change(&mut plans)?;
        save(&path, &plans)?;
        Ok(out)
    }

    fn schedule(&self, now: i64) -> Result<Value> {
        self.may_open_data()?;
        let plans: Plans = load(&self.home.join(NIGHTS))?;
        let (day, minute) = local_time(now);
        let workers: Vec<Value> = Workers::open(&self.home)?
            .names()?
            .into_iter()
            .map(|w| {
                let p = plans.get(&w).cloned().unwrap_or_default();
                let last = p
                    .last
                    .as_ref()
                    .map(|l| json!({"at": l.at, "result": l.result, "note": l.note}));
                json!({"worker": w, "on": p.on, "at": p.at, "until": p.until,
                       "next": p.next(day, minute).map(|s| now + s), "last": last,
                       "system_entry": system_entry(&w)})
            })
            .collect();
        let running = hold(&self.night)
            .as_ref()
            .map(|r| json!({"worker": r.worker, "since": r.since, "why": r.waits_for()}));
        let note = (hold(&self.turn).is_none())
            .then_some("Another open Langrad takes care of the nights right now");
        Ok(json!({"workers": workers, "running": running, "note": note}))
    }

    fn set_schedule(&self, v: &Value, now: i64) -> Result<Value> {
        self.may_open_data()?;
        let worker = text(v, "worker")?;
        Workers::open(&self.home)?.model(worker)?;
        let time = |name| Clock::try_from(text(v, name)?.to_string()).map_err(|e| anyhow!(e));
        let (on, at, until) = (yes_or_no(v, "on")?, time("at")?, time("until")?);
        self.plans(|plans| {
            let p = plans.entry(worker.into()).or_default();
            (p.on, p.at, p.until) = (on, at, until);
            Ok(())
        })?;
        self.schedule(now)
    }

    fn note_night(&self, worker: &str, result: &str, note: &str, now: i64) -> Result<()> {
        self.plans(|plans| {
            if let Some(l) = plans.get_mut(worker).and_then(|p| p.last.as_mut()) {
                (l.at, l.result, l.note) = (now, result.into(), note.into());
            }
            Ok(())
        })
    }

    /// Start `langrad night`, which waits for the charger, an idle computer
    /// and the other conditions by itself, and keeps out a second one.
    fn start_night(&self, worker: &str, night: i64, now: i64) -> Result<()> {
        let mut running = hold(&self.night);
        ensure!(running.is_none(), "a worker is learning already");
        let settings: Settings = load(&self.home.join(SETTINGS))?;
        let folder = self.home.join("workers").join(worker);
        fs::create_dir_all(&folder)?;
        // Written first: a start that kills this program is not repeated for ever.
        self.plans(|plans| {
            let p = plans.entry(worker.into()).or_default();
            let starts = match &p.last {
                Some(l) if l.night == night && l.result == "started" => l.starts + 1,
                _ => 1,
            };
            p.last = Some(Last {
                night,
                at: now,
                result: "started".into(),
                note: String::new(),
                starts,
            });
            Ok(())
        })?;
        let log = folder.join("night.log");
        let from = match fs::metadata(&log) {
            Ok(m) if m.len() < 1_000_000 => m.len(),
            _ => {
                crate::corrections::private_file(&log, true)?;
                0
            }
        };
        let out = File::options().append(true).open(&log)?;
        let mut command = Command::new(&self.program);
        command
            .args(["night", worker, "--only-if-new", "--until-closed"])
            .args(["--idle-minutes", &settings.idle_minutes.to_string()])
            .args(["--device", &settings.device])
            .env("LANGRAD_HOME", &self.home)
            .stdin(Stdio::piped())
            .stdout(out.try_clone()?)
            .stderr(out);
        if settings.on_battery {
            command.arg("--on-battery");
        }
        *running = Some(Running {
            worker: worker.into(),
            since: now,
            child: no_console(&mut command).spawn()?,
            log,
            from,
        });
        Ok(())
    }

    fn end_night(&self) {
        // Its entry stays "started", so the next Langrad continues it.
        if let Some(running) = hold(&self.night).take() {
            running.end();
        }
    }

    /// Look after the nights. Called again and again.
    fn nights(&self, make_room: impl Fn() -> bool, now: i64) -> Result<()> {
        let mut turn = hold(&self.turn);
        if turn.is_none() {
            let file = File::create(self.home.join("nights.lock"))?;
            if file.try_lock().is_err() {
                return Ok(());
            }
            *turn = Some(file);
        }
        drop(turn);
        let mut running = hold(&self.night);
        if let Some(r) = &mut *running {
            let Some(status) = r.child.try_wait()? else {
                return Ok(());
            };
            let (worker, tail) = (r.worker.clone(), r.tail());
            *running = None;
            drop(running);
            let (result, note) = outcome(status.success(), &tail);
            return self.note_night(&worker, result, &note, now);
        }
        drop(running);
        if self.may_work().is_err() || self.home.join("stopped").exists() {
            return Ok(());
        }
        let plans: Plans = load(&self.home.join(NIGHTS))?;
        let (day, minute) = local_time(now);
        let due = plans
            .iter()
            .find_map(|(w, p)| Some((w, p.due(day, minute)?)));
        let Some((worker, night)) = due else {
            return Ok(());
        };
        // One started by the system or in a terminal is going on.
        let other = File::create(self.home.join("night.lock"))?;
        if other.try_lock().is_err() {
            return Ok(());
        }
        drop(other);
        if !Workers::open(&self.home)?.names()?.contains(worker) {
            return self.plans(|plans| {
                plans.remove(worker);
                Ok(())
            });
        }
        if !make_room() {
            return Ok(());
        }
        self.start_night(worker, night, now)
    }

    /// Start the nights, tell the user what is new and keep the shown state
    /// right, for as long as the app is open.
    pub fn watch(self: Arc<Self>, hooks: Hooks) {
        if let Ok(s) = load::<Settings>(&self.home.join(SETTINGS)) {
            self.tell(&json!({"settings": s}));
        }
        self.tell(&json!({"state": *hold(&self.state)}));
        std::thread::spawn(move || {
            let mut said = String::new();
            let mut say = |e: anyhow::Error| {
                let e = format!("{e:#}");
                if e != said {
                    eprintln!("{e}");
                    said = e;
                }
            };
            for second in 0u64.. {
                let now = learn::now().unwrap_or_default();
                let paused = paused(&self.home);
                if paused {
                    (hooks.stop)();
                }
                if let Err(e) = self.nights(&hooks.make_room, now) {
                    say(e);
                }
                if second % 30 == 3
                    && self.may_open_data().is_ok()
                    && let Err(e) = self.news(now)
                {
                    say(e);
                }
                self.show_state(match () {
                    _ if paused => "paused",
                    _ if hold(&self.night).is_some() => "learning",
                    _ if (hooks.busy)() => "working",
                    _ => "ready",
                });
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }

    /// Call before this program ends.
    pub fn end(&self) {
        self.end_night();
    }

    /// New reports, changes that wait for a yes, and updates.
    fn news(&self, now: i64) -> Result<()> {
        let path = self.home.join(TOLD);
        // Nothing that is there at the first start is news.
        let first = !path.exists();
        let mut told: Told = load(&path)?;
        let before = serde_json::to_string(&told)?;
        let settings: Settings = load(&self.home.join(SETTINGS))?;
        let mut news = Vec::new();
        // Looking must not make a database.
        let workers = match self.home.join("workers.db").exists() {
            true => Workers::open(&self.home)?.names()?,
            false => vec![],
        };
        for w in workers {
            let Some(r) = night::latest(&self.home, &w)? else {
                continue;
            };
            let version = r["new_version"].as_i64().unwrap_or_default();
            if told.reports.insert(w.clone(), version) != Some(version) && settings.notify_reports {
                news.push(report_line(&w, &r));
            }
        }
        let waiting: Vec<_> = Changes::open(&self.home)?
            .list()?
            .into_iter()
            .filter(|c| c.state == State::Proposed && c.id > told.change)
            .collect();
        if let Some(newest) = waiting.iter().map(|c| c.id).max() {
            told.change = newest;
            if settings.notify_approvals {
                news.push(match &waiting[..] {
                    [one] => format!("A change to {} waits for your yes", one.file_names()),
                    all => format!("{} changes wait for your yes", all.len()),
                });
            }
        }
        // Once a day, and only if the user wants it.
        static LOOKED: Mutex<i64> = Mutex::new(0);
        let mut looked = hold(&LOOKED);
        if settings.check_updates && now - *looked > 86_400 {
            *looked = now;
            if let Ok(address) = Updater::address()
                && let Ok(Some(offer)) = self.look_for_update(address)
            {
                let version = offer.version.to_string();
                *hold(&self.offer) = Some(offer);
                if told.update != version {
                    news.push(format!("Version {version} of Langrad can be installed"));
                    told.update = version;
                }
            }
        }
        if first || serde_json::to_string(&told)? != before {
            save(&path, &told)?;
        }
        if !first {
            for line in news {
                self.tell(&json!({"notify": line}));
            }
        }
        Ok(())
    }

    // ---- Updates

    fn look_for_update(&self, address: &str) -> Result<Option<Offer>> {
        let updater = Updater::new(&self.home, VERSION)?;
        let scratch = self.home.join(".update-look");
        updater.look(update::from_web(address, &scratch, |_| ())?)
    }

    /// What going back would do, and the code that approves exactly that.
    fn way_back(&self, updater: &Updater) -> Result<Option<(Value, String)>> {
        let Some(back) = updater.back()? else {
            return Ok(None);
        };
        let left = updater
            .state()?
            .and_then(|s| s.current)
            .context("no update is installed")?
            .to_string();
        let to = back.map(|v| v.to_string());
        let note = match data::would_take_back(&self.home, &left)? {
            None => "Everything you saved stays as it is".to_string(),
            Some((_, names)) => {
                let what: Vec<&str> = STORES
                    .iter()
                    .filter(|s| names.iter().any(|n| n == s.name))
                    .map(|s| s.what)
                    .collect();
                format!(
                    "The earlier version cannot read what version {left} wrote. You get back as \
                     they were before that update: {}. What is there now is kept as a copy",
                    what.join(", ")
                )
            }
        };
        let digest = Sha256::digest(format!("{left}\0{to:?}\0{note}"));
        let approval: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        let version = to.unwrap_or_else(|| "the one you installed yourself".into());
        let shown = json!({"version": version, "approval": approval, "note": note});
        Ok(Some((shown, approval)))
    }

    fn updates(&self) -> Result<Value> {
        let place = Place::here();
        let updater = Updater::new(&self.home, VERSION)
            .and_then(|updater| Updater::address().map(|_| updater));
        let updater = match updater {
            Ok(updater) => updater,
            Err(e) => {
                return Ok(
                    json!({"set_up": false, "installed_as": place, "note": format!("{e:#}"), "version": VERSION,
                                 "offer": null, "job": null, "back": null, "last": null}),
                );
            }
        };
        let last = updater.state()?.and_then(|s| s.last);
        Ok(
            json!({"set_up": true, "installed_as": place, "note": null, "version": VERSION, "offer": *hold(&self.offer),
                  "job": *hold(&self.job), "last": last,
                  "back": self.way_back(&updater)?.map(|(shown, _)| shown)}),
        )
    }

    fn install(&self, yes: &str, now: i64) -> Result<Value> {
        let updater = Updater::new(&self.home, VERSION)?;
        let address = Updater::address()?;
        let offer = hold(&self.offer)
            .clone()
            .filter(|o| o.approval == yes)
            .context("not approved: look for updates again and say yes to what is shown then")?;
        let free = self.readings().0.free_bytes;
        ensure!(
            free.is_none_or(|free| free > offer.bytes.saturating_mul(3)),
            "there is not enough free disk space for the update"
        );
        let mut job = hold(&self.job);
        ensure!(
            job.as_ref()
                .is_none_or(|j| !["downloading", "checking"].contains(&j.step)),
            "an update is being installed already"
        );
        let version = offer.version.to_string();
        *job = Some(Job {
            version: version.clone(),
            step: "downloading",
            percent: 0,
            error: None,
        });
        drop(job);
        let scratch = self.home.join(".update");
        let (all, yes, job) = (offer.bytes, yes.to_string(), self.job.clone());
        std::thread::spawn(move || {
            let set = |change: &dyn Fn(&mut Job)| {
                if let Some(j) = &mut *hold(&job) {
                    change(j);
                }
            };
            let work = || -> Result<()> {
                let _ = fs::remove_dir_all(&scratch);
                let (count, shown) = (Mutex::new(0), job.clone());
                let count = Arc::new(count);
                let got = move |n: u64| {
                    let mut count = hold(&count);
                    *count += n;
                    if let Some(j) = &mut *hold(&shown) {
                        // The archive is smaller than what is in it.
                        j.percent = (*count * 100 / all.max(1)).min(99);
                    }
                };
                let from = update::from_web(address, &scratch.join("release"), got)?;
                updater.install(
                    from,
                    &yes,
                    |files| {
                        set(&|j| j.step = "checking");
                        let trial = scratch.join("trial");
                        launch::starts(files, &version, &trial, Duration::from_secs(60))
                    },
                    now,
                )?;
                Ok(())
            };
            let result = work();
            let _ = fs::remove_dir_all(&scratch);
            set(&|j| match &result {
                Ok(()) => (j.step, j.percent) = ("ready", 100),
                Err(e) => (j.step, j.error) = ("failed", Some(format!("{e:#}"))),
            });
        });
        self.updates()
    }

    // ---- Recovery

    fn recovery(&self) -> Result<Value> {
        let all = data::copies(&self.home)?;
        // Not known if a new version cannot even make empty databases.
        let readable = data::reader(&self.home, STORES).ok();
        let usable = |c: &data::Copy| readable.as_ref().is_some_and(|r| r(c));
        let copies: Vec<Value> = all
            .iter()
            .map(|c| {
                json!({"id": c.id, "at": c.at, "why": c.why, "program": c.program,
                       "bytes": c.files.iter().map(|f| f.size).sum::<u64>(),
                       "databases": c.files.iter().map(|f| &f.name).collect::<Vec<_>>(),
                       "usable": usable(c), "approval": c.approval()})
            })
            .collect();
        let damaged: Vec<Value> = data::damaged(&self.home, STORES)?
            .into_iter()
            .map(|(name, problem)| {
                let copy = all.iter().find(|c| {
                    usable(c)
                        && c.files
                            .iter()
                            .any(|f| f.name == name && f.version.is_some())
                });
                let what = STORES.iter().find(|s| s.name == name).map(|s| s.what);
                json!({"database": name, "problem": problem, "what": what,
                       "copy": copy.map(|c| &c.id)})
            })
            .collect();
        Ok(json!({"data": *hold(&self.data), "copies": copies, "damaged": damaged}))
    }
}

fn outcome(success: bool, tail: &str) -> (&'static str, String) {
    if !success {
        let line = tail
            .lines()
            .rfind(|l| l.starts_with("error: "))
            .map_or("it ended without saying why; see night.log", |l| &l[7..]);
        return ("failed", line.to_string());
    }
    let nothing = tail.contains("nothing new to learn");
    let note = if nothing {
        "there was nothing new to learn"
    } else {
        "the morning report is ready"
    };
    ("done", note.into())
}

fn report_line(worker: &str, r: &Value) -> String {
    let (old, new, total) = (&r["old_passed"], &r["new_passed"], &r["total"]);
    let result = match r["verdict"].as_str() {
        Some("better") => "is better. You decide whether to use it",
        Some("worse") => "is worse and was not kept",
        _ => "is not proven to be better. You decide whether to use it",
    };
    format!(
        "Morning report for {worker}: the new version solves {new} of {total} tasks, before it \
         was {old}. It {result}"
    )
}

/// Whether macOS itself starts the nights of this worker.
fn system_entry(worker: &str) -> bool {
    cfg!(target_os = "macos")
        && std::env::home_dir().is_some_and(|h| {
            h.join(format!("Library/LaunchAgents/langrad.night.{worker}.plist"))
                .exists()
        })
}

fn output(command: &str, args: &[&str]) -> Option<String> {
    let out = no_console(Command::new(command).args(args)).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// The processor and the memory in bytes. They do not change while running.
fn computer() -> &'static (Option<String>, Option<u64>) {
    static FOUND: OnceLock<(Option<String>, Option<u64>)> = OnceLock::new();
    FOUND.get_or_init(|| {
        if cfg!(target_os = "macos") {
            let ask = |name| output("/usr/sbin/sysctl", &["-n", name]);
            let memory = ask("hw.memsize").and_then(|s| s.parse().ok());
            (ask("machdep.cpu.brand_string"), memory)
        } else if cfg!(windows) {
            let question = "(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory";
            let memory = output("powershell", &["-NoProfile", "-Command", question]);
            let chip = std::env::var("PROCESSOR_IDENTIFIER").ok();
            (chip, memory.and_then(|s| s.parse().ok()))
        } else {
            let line = |file: &str, name: &str| {
                let all = fs::read_to_string(file).ok()?;
                let line = all.lines().find(|l| l.starts_with(name))?;
                Some(line.split_once(':')?.1.trim().to_string())
            };
            let memory = line("/proc/meminfo", "MemTotal").and_then(|s| kilobytes(&s));
            (line("/proc/cpuinfo", "model name"), memory)
        }
    })
}

/// Reads "1,234 K" and "1234 kB" as bytes.
fn kilobytes(s: &str) -> Option<u64> {
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    Some(digits.parse::<u64>().ok()? * 1024)
}

/// The memory this program uses.
fn memory_used() -> Option<u64> {
    let id = std::process::id().to_string();
    if cfg!(windows) {
        let filter = format!("PID eq {id}");
        let row = output("tasklist", &["/FI", &filter, "/FO", "CSV", "/NH"])?;
        return kilobytes(row.trim_end_matches('"').rsplit('"').next()?);
    }
    kilobytes(&output("ps", &["-o", "rss=", "-p", &id])?)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Lab {
        dir: PathBuf,
        system: Arc<System>,
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            self.system.end();
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    impl Lab {
        /// `night` is what the program does when it is started for a night.
        fn new(name: &str, night: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("langrad-sys-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            let home = dir.join("home");
            fs::create_dir_all(&home).unwrap();
            let program = dir.join("langrad");
            fs::write(
                &program,
                format!("#!/bin/sh\necho \"$@\" >>\"$LANGRAD_HOME/started\"\n{night}\n"),
            )
            .unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            Workers::open(&home).unwrap().create("w", "m").unwrap();
            let system = System {
                program: program.clone(),
                logins: Ok(dir.join("logins")),
                start: Some(program),
                ..System::open(&home, false).unwrap()
            };
            Self {
                dir,
                system: Arc::new(system),
            }
        }

        fn home(&self) -> &Path {
            &self.system.home
        }

        fn ask(&self, name: &str, v: Value) -> Result<Value> {
            self.system.command(name, &v).expect("a known command")
        }

        fn refused(&self, name: &str, v: Value) -> String {
            format!("{:#}", self.ask(name, v).unwrap_err())
        }

        fn started(&self) -> usize {
            let all = fs::read_to_string(self.home().join("started")).unwrap_or_default();
            all.lines().count()
        }

        fn last(&self) -> Value {
            self.ask("schedule", json!({})).unwrap()["workers"][0]["last"].clone()
        }

        /// Look after the nights until something holds.
        fn until(&self, now: i64, done: impl Fn(&Self) -> bool) {
            for _ in 0..200 {
                self.system.nights(|| true, now).unwrap();
                if done(self) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("it took too long");
        }

        fn every_night(&self) {
            let plan = json!({"worker": "w", "on": true, "at": "00:00", "until": "00:00"});
            self.ask("schedule-set", plan).unwrap();
        }
    }

    #[test]
    fn settings_are_checked_and_kept() {
        let lab = Lab::new("settings", "");
        let all = lab.ask("settings", json!({})).unwrap();
        assert_eq!(all["keep_running"], false);
        assert_eq!(all["check_updates"], false);
        assert_eq!(all["idle_minutes"], 10);
        let all = lab
            .ask("settings-save", json!({"idle_minutes": 0, "device": "cpu"}))
            .unwrap();
        assert_eq!(
            (&all["idle_minutes"], &all["device"]),
            (&json!(0), &json!("cpu"))
        );
        for bad in [
            json!({"idle_minutes": 241}),
            json!({"idle_minutes": -1}),
            json!({"device": "abacus"}),
            json!({"keep_running": "yes"}),
            json!({"login": {"on": true}}),
            json!([1]),
        ] {
            lab.refused("settings-save", bad);
        }
        assert_eq!(lab.ask("settings", json!({})).unwrap(), all);
        assert_eq!(device(lab.home()), Device::Cpu);
        // A damaged file is reported, and saving repairs it.
        fs::write(lab.home().join(SETTINGS), "{").unwrap();
        assert!(lab.refused("settings", json!({})).contains(SETTINGS));
        lab.ask("settings-save", json!({})).unwrap();
        assert_eq!(lab.ask("settings", json!({})).unwrap()["idle_minutes"], 10);
        assert!(lab.system.command("chats", &json!({})).is_none());
    }

    #[test]
    fn starts_at_login_only_after_a_choice() {
        let mut lab = Lab::new("login", "");
        let folder = lab.dir.join("logins");
        let on = |lab: &Lab| lab.ask("settings", json!({})).unwrap()["login"].clone();
        assert_eq!(
            on(&lab),
            json!({"possible": true, "on": false, "why": null})
        );
        assert!(!folder.exists());
        lab.refused("login-set", json!({}));
        lab.ask("login-set", json!({"on": true})).unwrap();
        assert_eq!(on(&lab)["on"], true);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        lab.ask("login-set", json!({"on": false})).unwrap();
        assert_eq!(on(&lab)["on"], false);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        // In a browser there is no window to start.
        Arc::get_mut(&mut lab.system).unwrap().start = None;
        assert_eq!(on(&lab)["possible"], false);
        assert!(
            lab.refused("login-set", json!({"on": true}))
                .contains("browser")
        );
    }

    fn plan(at: &str, until: &str) -> Plan {
        let clock = |s: &str| Clock::try_from(s.to_string()).unwrap();
        Plan {
            on: true,
            at: clock(at),
            until: clock(until),
            last: None,
        }
    }

    #[test]
    fn a_night_can_pass_midnight() {
        let p = plan("23:00", "06:00");
        assert_eq!(p.due(10, 22 * 60 + 59), None);
        assert_eq!(p.due(10, 23 * 60), Some(10));
        assert_eq!(p.due(11, 5 * 60 + 59), Some(10));
        assert_eq!(p.due(11, 6 * 60), None);
        assert_eq!(p.next(10, 22 * 60), Some(3600));
        assert_eq!(p.next(11, 5), Some(0));
        let p = plan("01:00", "07:00");
        assert_eq!(p.due(10, 59), None);
        assert_eq!(p.due(10, 60), Some(10));
        assert_eq!(p.next(10, 420), Some(18 * 3600));
        assert_eq!(plan("00:00", "00:00").due(10, 1439), Some(10));
        assert_eq!(Plan { on: false, ..p }.due(10, 60), None);
    }

    #[test]
    fn a_night_is_done_once() {
        let mut p = plan("01:00", "07:00");
        let last = |night, result: &str, starts| {
            Some(Last {
                night,
                at: 0,
                result: result.into(),
                note: String::new(),
                starts,
            })
        };
        for (l, due) in [
            (last(9, "done", 1), Some(10)),
            (last(10, "done", 1), None),
            (last(10, "failed", 1), None),
            // Langrad was closed in the middle.
            (last(10, "started", 1), Some(10)),
            (last(10, "started", MOST_STARTS), None),
            // The clock was set back.
            (last(11, "done", 1), None),
        ] {
            p.last = l;
            assert_eq!(p.due(10, 90), due);
        }
        // After a finished night the next one is shown.
        p.last = last(10, "done", 1);
        assert_eq!(p.next(10, 90), Some(23 * 3600 + 1800));
    }

    #[test]
    fn times_are_checked() {
        for bad in ["24:00", "1:30", "aa:10", "10:60", "+1:00", "", "01:30:00"] {
            assert!(Clock::try_from(bad.to_string()).is_err(), "{bad}");
        }
        assert_eq!(String::from(Clock(90)), "01:30");
    }

    #[test]
    fn learns_in_the_night_and_only_once() {
        let lab = Lab::new(
            "night",
            "echo 'waiting: the charger is not connected' >&2\ncat >/dev/null",
        );
        let now = learn::now().unwrap();
        lab.until(now, |_| true);
        assert_eq!(lab.started(), 0, "nothing is planned");
        for bad in [
            json!({"worker": "nobody", "on": true, "at": "01:00", "until": "02:00"}),
            json!({"worker": "../w", "on": true, "at": "01:00", "until": "02:00"}),
            json!({"worker": "w", "on": true, "at": "25:00", "until": "02:00"}),
            json!({"worker": "w", "at": "01:00", "until": "02:00"}),
        ] {
            lab.refused("schedule-set", bad);
        }
        lab.ask("settings-save", json!({"idle_minutes": 3, "device": "cpu"}))
            .unwrap();
        lab.every_night();

        // Not while the model is in use, and not while all work is paused.
        lab.system.nights(|| false, now).unwrap();
        lab.ask("pause", json!({})).unwrap();
        lab.system.nights(|| true, now).unwrap();
        assert_eq!(lab.started(), 0);
        assert!(
            lab.refused("schedule-now", json!({"worker": "w"}))
                .contains("paused")
        );
        lab.ask("resume", json!({})).unwrap();

        // Not while another program does the work of a night.
        let other = File::create(lab.home().join("night.lock")).unwrap();
        other.lock().unwrap();
        lab.system.nights(|| true, now).unwrap();
        assert_eq!(lab.started(), 0);
        drop(other);

        let waits = |lab: &Lab| {
            let s = lab.ask("schedule", json!({})).unwrap();
            s["running"]["why"] == "the charger is not connected"
        };
        lab.until(now, waits);
        assert_eq!(
            fs::read_to_string(lab.home().join("started")).unwrap(),
            "night w --only-if-new --until-closed --idle-minutes 3 --device cpu\n"
        );
        assert!(
            lab.refused("schedule-now", json!({"worker": "w"}))
                .contains("already")
        );
        assert!(
            lab.refused("recovery-copy", json!({}))
                .contains("learning right now")
        );

        // A second open Langrad starts nothing.
        let second = System {
            program: lab.system.program.clone(),
            ..System::open(lab.home(), false).unwrap()
        };
        second.nights(|| true, now).unwrap();
        assert!(second.schedule(now).unwrap()["note"].is_string());
        assert_eq!(lab.started(), 1);

        lab.ask("schedule-cancel", json!({})).unwrap();
        assert_eq!(lab.last()["note"], "ended by you");
        lab.refused("schedule-cancel", json!({}));
        lab.until(now, |_| true);
        assert_eq!(lab.started(), 1);
        // The next night it starts again.
        lab.until(now + 86_400, |lab| lab.started() == 2);
    }

    #[test]
    fn a_night_that_was_cut_off_goes_on() {
        let lab = Lab::new("cut", "cat >/dev/null");
        let now = learn::now().unwrap();
        lab.every_night();
        for n in 1..=MOST_STARTS as usize {
            lab.until(now, |lab| lab.started() == n);
            // Langrad is closed, and opened again.
            lab.system.end();
            assert_eq!(lab.last()["result"], "started");
        }
        lab.until(now, |_| true);
        assert_eq!(lab.started(), MOST_STARTS as usize);
    }

    #[test]
    fn the_end_of_a_night_is_told() {
        for (program, result, note) in [
            (
                "echo nothing new to learn since the last night",
                "done",
                "nothing new",
            ),
            ("echo 'Morning report for w'", "done", "report is ready"),
            ("echo 'error: no room' >&2; exit 1", "failed", "no room"),
            ("exit 1", "failed", "night.log"),
        ] {
            let lab = Lab::new("end", program);
            lab.every_night();
            let now = learn::now().unwrap();
            lab.until(now, |lab| lab.last()["result"] == result);
            assert!(lab.last()["note"].as_str().unwrap().contains(note));
            lab.until(now, |_| true);
            assert_eq!(lab.started(), 1);
        }
    }

    #[test]
    fn pausing_refuses_new_work_until_resumed() {
        let lab = Lab::new("pause", "");
        lab.system.may_work().unwrap();
        for _ in 0..2 {
            assert_eq!(lab.ask("pause", json!({})).unwrap()["state"], "paused");
        }
        assert!(
            lab.system
                .may_work()
                .unwrap_err()
                .to_string()
                .contains("paused")
        );
        lab.system.may_open_data().unwrap();
        // It survives a restart.
        assert!(System::open(lab.home(), false).unwrap().may_work().is_err());
        for _ in 0..2 {
            assert_eq!(lab.ask("resume", json!({})).unwrap()["state"], "ready");
        }
        lab.system.may_work().unwrap();
    }

    #[test]
    fn without_a_release_key_updates_say_so() {
        let lab = Lab::new("updates", "");
        if Updater::address().is_ok() {
            return;
        }
        let all = lab.ask("updates", json!({})).unwrap();
        assert_eq!(
            (&all["set_up"], &all["offer"]),
            (&json!(false), &Value::Null)
        );
        assert!(
            all["note"]
                .as_str()
                .unwrap()
                .contains("cannot look for updates")
        );
        for name in [
            "update-check",
            "update-install",
            "update-restart",
            "update-back",
        ] {
            let e = lab.refused(name, json!({"approval": "x"}));
            assert!(e.contains("cannot look for updates"), "{name}: {e}");
        }
    }

    #[test]
    fn every_database_is_known() {
        let lab = Lab::new("stores", "");
        for s in STORES {
            (s.open)(lab.home()).unwrap();
        }
        Changes::open(lab.home()).unwrap();
        let mut found: Vec<String> = fs::read_dir(lab.home())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".db"))
            .collect();
        found.sort();
        let mut known: Vec<&str> = STORES.iter().map(|s| s.name).collect();
        known.sort();
        assert_eq!(found, known);
    }

    #[test]
    fn data_can_be_recovered_from_the_page() {
        let lab = Lab::new("recovery", "");
        Chats::open(lab.home())
            .unwrap()
            .remember("", "tea")
            .unwrap();
        let all = lab.ask("recovery-copy", json!({})).unwrap();
        let copy = all["copies"][0].clone();
        assert_eq!(copy["usable"], true);
        let chats = lab.home().join("chats.db");
        fs::write(&chats, "this is not a database any more").unwrap();
        let opened = System::open(lab.home(), false).unwrap();
        let ask = |name: &str, v: Value| opened.command(name, &v).unwrap();
        let all = ask("recovery", json!({})).unwrap();
        assert_eq!(all["data"]["state"], "damaged");
        assert_eq!(all["damaged"][0]["database"], "chats.db");
        assert_eq!(all["damaged"][0]["copy"], copy["id"]);
        // The rest still works.
        opened.may_work().unwrap();
        assert!(
            ask(
                "recovery-fresh",
                json!({"database": "chats.db", "approval": ""})
            )
            .is_err()
        );
        assert!(
            ask(
                "recovery-restore",
                json!({"copy": copy["id"], "approval": "x"})
            )
            .is_err()
        );
        let yes = json!({"copy": copy["id"], "approval": copy["approval"], "database": "chats.db"});
        let all = ask("recovery-restore", yes).unwrap();
        assert_eq!(all["data"]["state"], "ready");
        assert_eq!(Chats::open(lab.home()).unwrap().notes().unwrap().len(), 1);
        let all = ask("recovery-forget", json!({"copy": copy["id"]})).unwrap();
        let left = all["copies"].as_array().unwrap();
        assert!(left.iter().all(|c| c["id"] != copy["id"]));
        let kept = |c: &&Value| c["why"].as_str().unwrap().contains("a copy was put back");
        assert_eq!(
            left.iter().filter(kept).count(),
            1,
            "the damaged one is kept"
        );
    }

    #[test]
    fn old_keys_do_not_come_back_with_old_data() {
        let lab = Lab::new("old-keys", "");
        let now = learn::now().unwrap();
        let gateway = || gateway::Store::open(lab.home()).unwrap();
        let new = gateway::NewKey {
            account: "me".into(),
            project: "p".into(),
            name: "n".into(),
            scopes: vec![gateway::Scope::Models],
            place: gateway::Place::ThisComputer,
            expires: now + 86_400,
            most_units: None,
            most_paid: 0,
            per_minute: 60,
        };
        let (_, secret) = gateway().create_key(&new, now).unwrap();
        let works = || gateway().enter(&secret.0, None, now).is_ok();
        assert!(works());
        let copy = lab.ask("recovery-copy", json!({})).unwrap()["copies"][0].clone();
        gateway().revoke_all_keys("me", now).unwrap();
        assert!(!works());

        // Everything but keys: nothing has to end.
        let all = json!({"copy": copy["id"], "approval": copy["approval"]});
        let done = lab.ask("recovery-restore", all.clone()).unwrap();
        assert_eq!(done["data"]["note"], "");
        // The keys themselves: the old key is there again, but ended.
        let mut keys = all;
        keys["database"] = json!("gateway.db");
        let done = lab.ask("recovery-restore", keys).unwrap();
        let note = done["data"]["note"].as_str().unwrap();
        assert!(note.contains("make new API keys"), "{note}");
        assert!(!works());
        // Told once, and later keys are left alone.
        assert_eq!(prepare(lab.home(), true).unwrap().note, "");
        let (_, secret) = gateway().create_key(&new, now).unwrap();
        prepare(lab.home(), true).unwrap();
        assert!(gateway().enter(&secret.0, None, now).is_ok());
    }

    #[test]
    fn newer_data_is_not_touched() {
        let lab = Lab::new("newer", "");
        // As a version of the future would leave it
        let path = lab.home().join("workers.db");
        let mut raw = fs::read(&path).unwrap();
        raw[60..64].copy_from_slice(&99u32.to_be_bytes());
        fs::write(&path, &raw).unwrap();
        fs::remove_file(lab.home().join("data.json")).unwrap();
        assert!(
            ensure_ready(lab.home())
                .unwrap_err()
                .to_string()
                .contains("Start the newer")
        );
        let opened = System::open(lab.home(), false).unwrap();
        assert!(opened.may_open_data().is_err());
        opened.nights(|| true, learn::now().unwrap()).unwrap();
        assert!(opened.command("schedule", &json!({})).unwrap().is_err());
        assert!(opened.command("system", &json!({})).unwrap().is_ok());
        assert_eq!(fs::read(&path).unwrap(), raw);
    }

    #[test]
    fn this_computer_is_described() {
        let lab = Lab::new("facts", "");
        let all = lab.ask("system", json!({})).unwrap();
        assert!(all["device"]["memory"].as_u64().unwrap() > 1 << 30);
        assert!(all["now"]["memory_used"].as_u64().unwrap() > 1 << 20);
        assert_eq!(all["data"]["state"], "ready");
        assert_eq!(kilobytes("1,234 K"), Some(1234 * 1024));
        assert_eq!(kilobytes("no"), None);
    }

    #[test]
    fn only_new_things_are_news() {
        let lab = Lab::new("news", "");
        let told = || load::<Told>(&lab.home().join(TOLD)).unwrap();
        let reports = lab.home().join("workers/w/reports");
        fs::create_dir_all(&reports).unwrap();
        fs::write(lab.dir.join("addon"), "test data").unwrap();
        let mut db = Workers::open(lab.home()).unwrap();
        for n in 1..3 {
            db.add("w", &lab.dir.join("addon"), "").unwrap();
            let r = json!({"worker": "w", "started": 0, "ended": 1, "device": "", "learned_from": 1,
                "corrections_not_allowed": 0, "tasks_left_out": 0, "pauses": [], "old_version": 0,
                "new_version": n, "old_passed": 1, "new_passed": 2, "total": 3, "newly_fixed": [],
                "newly_broken": [], "luck": 0.5, "verdict": "better"});
            fs::write(reports.join(format!("{n}.json")), r.to_string()).unwrap();
            lab.system.news(0).unwrap();
            assert_eq!(told().reports["w"], n);
        }
        let r = json!({"old_passed": 1, "new_passed": 2, "total": 3, "verdict": "worse"});
        assert_eq!(
            report_line("w", &r),
            "Morning report for w: the new version solves 2 of 3 tasks, before it was 1. It is \
             worse and was not kept"
        );
    }
}

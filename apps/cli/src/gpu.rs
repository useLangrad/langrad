//! Teaching a worker on a rented graphics card. The machine belongs to Runpod
//! and is rented with the person's own key there, so they pay Runpod and
//! nobody else. It only gets the model, what this worker may learn from, and
//! what it learned before. It ends when the work is done, when the time the
//! person allowed is over, or when they stop it, and everything on it goes.

use crate::{
    corrections::private_file,
    machine::{self, BEFORE, PART, Task},
    teach,
    training::Lessons,
    workers,
};
use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;
use engine::{
    Config, Device,
    adapter::Adapter,
    store::{Manifest, Store},
};
use learn::Corrections;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, IsTerminal, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime},
};

const API: &str = "https://api.runpod.io/v2";
const MACHINE: &str = "https://{id}-8000.proxy.runpod.net";
const PROGRAM: &str = concat!(
    "https://github.com/useLangrad/langrad-app/releases/download/v",
    env!("CARGO_PKG_VERSION"),
    "/Langrad-linux.deb"
);
/// The one the engine was tested in, see docs/evidence/2026-12-28-cloud-check.md
const IMAGE: &str = "runpod/pytorch:1.0.2-cu1281-torch280-ubuntu2404";
const FILE: &str = "gpu.json";
/// From renting to the first answer: the system, its libraries and Langrad
const START: Duration = Duration::from_secs(20 * 60);
/// How often the work is offered to a machine that answers but does not take it
const START_TRIES: u32 = 30;

#[derive(Subcommand)]
pub enum Command {
    /// Save your Runpod key on this computer. It is read from the keyboard.
    Connect,
    /// Erase the key from this computer
    Disconnect,
    /// Show the graphics cards that are free now, and what they cost
    List {
        /// Only those large enough for this worker
        #[arg(long)]
        worker: Option<String>,
    },
    /// Rent one, teach the worker there, and fetch what it learned
    Teach {
        worker: String,
        /// As shown by `gpu list`; without it, the cheapest that fits
        #[arg(long)]
        gpu: Option<String>,
        /// The machine ends after so many minutes, finished or not
        #[arg(long, default_value_t = 60)]
        minutes: u64,
        /// Do not ask before renting
        #[arg(long)]
        yes: bool,
    },
    /// Go on with a machine after this program was closed
    Continue,
    /// End the rented machine now
    Stop,
    /// Used on the rented machine
    #[command(hide = true)]
    Machine {
        #[arg(long)]
        minutes: u64,
        #[arg(long, default_value = "gpu")]
        device: Device,
    },
}

#[derive(Serialize, Deserialize, Clone)]
struct Account {
    key: String,
    #[serde(default = "api")]
    api: String,
    #[serde(default = "address")]
    machine: String,
    #[serde(default = "program")]
    program: String,
    #[serde(default)]
    rented: Option<Rented>,
}

fn api() -> String {
    API.into()
}
fn address() -> String {
    MACHINE.into()
}
fn program() -> String {
    PROGRAM.into()
}

#[derive(Serialize, Deserialize, Clone)]
struct Rented {
    /// Chosen here before renting, so that the machine is found again even if
    /// the answer to the order was lost
    name: String,
    id: Option<String>,
    secret: String,
    worker: String,
    gpu: String,
    /// Dollars an hour
    price: f64,
    since: u64,
    minutes: u64,
}

impl Rented {
    fn cost(&self) -> f64 {
        let hours = now().saturating_sub(self.since) as f64 / 3600.0;
        self.price * hours.min(self.minutes as f64 / 60.0)
    }

    fn seen(&self) -> Value {
        json!({"worker": self.worker, "gpu": self.gpu, "price": self.price,
               "minutes": self.minutes, "spent": self.cost(), "id": self.id})
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Offer {
    pub id: String,
    pub name: String,
    /// GB
    pub memory: u64,
    /// Dollars an hour
    pub price: f64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Seconds since 1970 the way Runpod wants them: 2026-12-30T07:00:00Z
fn written(seconds: u64) -> String {
    let (mut days, rest) = (seconds / 86400, seconds % 86400);
    let leap = |y: u64| (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400);
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for long in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < long {
            break;
        }
        days -= long;
        month += 1;
    }
    let (h, m, s) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year}-{month:02}-{:02}T{h:02}:{m:02}:{s:02}Z", days + 1)
}

fn read(home: &Path) -> Result<Option<Account>> {
    match fs::read(home.join(FILE)) {
        Ok(raw) => Ok(Some(serde_json::from_slice(&raw).context(FILE)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn save(home: &Path, a: &Account) -> Result<()> {
    // Written beside it first, so that a crash leaves the old one.
    let new = home.join("gpu.json.new");
    let mut f = private_file(&new, true)?;
    f.write_all(&serde_json::to_vec_pretty(a)?)?;
    f.sync_all()?;
    Ok(fs::rename(new, home.join(FILE))?)
}

fn account(home: &Path) -> Result<Account> {
    read(home)?.context("connect your Runpod account first: `langrad gpu connect`")
}

/// Whether there is a key, and the machine that is rented now
pub fn state(home: &Path) -> Result<Value> {
    let a = read(home)?;
    let rented = a.as_ref().and_then(|a| a.rented.as_ref());
    Ok(json!({"connected": a.is_some(), "rented": rented.map(Rented::seen)}))
}

pub fn connect(home: &Path, key: &str) -> Result<()> {
    let key = key.trim();
    ensure!(
        (16..=200).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic()),
        "this is not a Runpod key; make one at https://console.runpod.io/user/settings"
    );
    let mut a = match read(home)? {
        Some(a) => {
            ensure!(a.rented.is_none(), "a machine is rented; stop it first");
            a
        }
        None => Account {
            key: String::new(),
            api: api(),
            machine: address(),
            program: program(),
            rented: None,
        },
    };
    a.key = key.into();
    // It must be able to see and to end machines, not only to start them.
    Runpod::new(&a).call("GET", "/pods?limit=1", None)?;
    save(home, &a)
}

pub fn disconnect(home: &Path) -> Result<()> {
    let a = account(home)?;
    // Without the key it could no longer be stopped from here.
    ensure!(a.rented.is_none(), "a machine is rented; stop it first");
    Ok(fs::remove_file(home.join(FILE))?)
}

// ---- Runpod

struct Runpod<'a> {
    a: &'a Account,
    agent: ureq::Agent,
}

/// It may not send a secret on to another address.
fn agent(wait: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(wait)))
        .build()
        .into()
}

impl<'a> Runpod<'a> {
    fn new(a: &'a Account) -> Self {
        Self {
            a,
            agent: agent(60),
        }
    }

    /// The status and what was answered. An error means that nobody knows
    /// whether it was done.
    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value)> {
        let q = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.a.api))
            .header("Authorization", format!("Bearer {}", self.a.key))
            .header("Content-Type", "application/json")
            .body(body.map(Value::to_string).unwrap_or_default())?;
        let mut reply = self.agent.run(q).context("Runpod does not answer")?;
        let status = reply.status().as_u16();
        let raw = reply
            .body_mut()
            .with_config()
            .limit(8 << 20)
            .read_to_vec()?;
        Ok((status, serde_json::from_slice(&raw).unwrap_or_default()))
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let (status, v) = self.send(method, path, body)?;
        match status {
            200..=299 => Ok(v),
            _ => Err(refused(status, &v)),
        }
    }

    fn offers(&self) -> Result<Vec<Offer>> {
        let v = self.call(
            "GET",
            "/catalog/gpus?include=AVAILABILITY&product=POD&cloud=SECURE",
            None,
        )?;
        Ok(offers(&v))
    }

    /// None if there is no such machine any more
    fn pod(&self, id: &str) -> Result<Option<Value>> {
        match self.send("GET", &format!("/pods/{id}"), None)? {
            (200, v) => Ok(Some(v)),
            (404, _) => Ok(None),
            (status, v) => Err(refused(status, &v)),
        }
    }

    /// End every machine of this name; it is gone when this returns.
    fn end(&self, r: &Rented) -> Result<()> {
        let mut ids: Vec<String> = r.id.iter().cloned().collect();
        if ids.is_empty() {
            let v = self.call("GET", "/pods?limit=100", None)?;
            let all = v["pods"].as_array().context("Runpod sent no list")?;
            let mine = all.iter().filter(|p| p["name"] == json!(r.name));
            ids.extend(mine.filter_map(|p| p["id"].as_str().map(String::from)));
        }
        for id in ids {
            match self.send("DELETE", &format!("/pods/{id}"), None)? {
                (200..=299 | 404, _) => {}
                (status, v) => return Err(refused(status, &v)),
            }
        }
        Ok(())
    }
}

fn refused(status: u16, v: &Value) -> anyhow::Error {
    let why = ["detail", "title", "error", "message"]
        .iter()
        .find_map(|k| v[*k].as_str())
        .unwrap_or("no reason given");
    let why: String = why.chars().filter(|c| !c.is_control()).take(300).collect();
    match status {
        401 | 403 => anyhow::anyhow!("Runpod refuses this key: {why}"),
        _ => anyhow::anyhow!("Runpod refuses it ({status}): {why}"),
    }
}

/// Cards made for graphics, free now in Runpod's own houses, the cheapest first.
fn offers(v: &Value) -> Vec<Offer> {
    let all = v["gpus"].as_array().into_iter().flatten();
    let mut good: Vec<Offer> = all
        .filter(|g| {
            let name = g["name"].as_str().unwrap_or_default();
            g["manufacturer"] == "NVIDIA"
                && g["secure"] == json!(true)
                && ["LOW", "MEDIUM", "HIGH"].contains(&g["availability"].as_str().unwrap_or(""))
                && ["RTX", "L4", "A40"].iter().any(|k| name.contains(k))
                // A share of a card has other rules.
                && !name.contains("MIG")
        })
        .filter_map(|g| {
            Some(Offer {
                id: g["id"].as_str()?.into(),
                name: g["name"].as_str()?.into(),
                memory: g["memory"].as_u64()?,
                price: g["price"]["secure"].as_f64().filter(|p| *p > 0.0)?,
            })
        })
        .collect();
    good.sort_by(|a, b| a.price.total_cmp(&b.price));
    good
}

/// GB of graphics memory for teaching: the weights, the way back through them
/// and the system. 1.7B in 16 bits took 6.0 GB.
fn needed(m: &Manifest) -> u64 {
    let size: u64 = m.files.iter().map(|f| f.size).sum();
    (size * 3 / 2).div_ceil(1 << 30) + 2
}

fn manifest(store: &Store, model: &str) -> Result<Manifest> {
    let mut all = store.list()?.into_iter();
    all.find(|m| m.name == model)
        .with_context(|| format!("model {model} is not installed"))
}

/// What can be rented for this worker, or for any
pub fn list(home: &Path, store: &Store, worker: Option<&str>) -> Result<Vec<Offer>> {
    let a = account(home)?;
    let mut all = Runpod::new(&a).offers()?;
    if let Some(w) = worker {
        let need = needed(&manifest(store, &workers::active(home, w)?.model)?);
        all.retain(|o| o.memory >= need);
        ensure!(
            !all.is_empty(),
            "no card with {need} GB is free right now; try again later"
        );
    }
    Ok(all)
}

/// What runs there: the libraries of the graphics card, Langrad, and nothing
/// else. Whatever fails or takes too long ends the machine.
fn commands(program: &str, minutes: u64) -> Vec<String> {
    let work = format!(
        "set -e; apt-get update -qq; \
         apt-get install -y -qq libvulkan1 libegl1 libgl1 libx11-6 libxext6 >/dev/null; \
         curl -fsSL --retry 3 -o /tmp/langrad.deb '{program}'; \
         dpkg-deb -x /tmp/langrad.deb /opt/langrad; \
         exec /opt/langrad/usr/bin/langrad gpu machine --minutes {minutes}"
    );
    let all = ["timeout", &format!("{}m", minutes), "bash", "-c", &work];
    all.map(String::from).to_vec()
}

fn order(a: &Account, r: &Rented, gpu: &str) -> Value {
    json!({
        "name": r.name,
        "image": IMAGE,
        "cloud": "SECURE",
        "gpu": {"id": gpu, "count": 1},
        "disk": 40,
        "ports": [format!("{}/http", machine::PORT)],
        "env": {"LANGRAD_GPU_SECRET": r.secret, "LANGRAD_HOME": "/root/langrad",
                "NVIDIA_DRIVER_CAPABILITIES": "all"},
        "entrypoint": ["/usr/bin/env"],
        "cmd": commands(&a.program, r.minutes),
        // Gone as soon as the program ends, and stopped by Runpod itself if
        // even that fails.
        "restarts": {"policy": "NEVER", "terminateOnExit": true},
        "stopAt": written(r.since + r.minutes * 60 + 300),
    })
}

fn secret() -> Result<String> {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).map_err(|e| anyhow::anyhow!("no source of random numbers: {e}"))?;
    Ok(seed.iter().map(|b| format!("{b:02x}")).collect())
}

/// Rent a machine. Afterwards `follow` does the work on it.
pub fn rent(home: &Path, store: &Store, worker: &str, offer: &Offer, minutes: u64) -> Result<()> {
    ensure!(
        (10..=1440).contains(&minutes),
        "choose between 10 minutes and 24 hours"
    );
    let mut a = account(home)?;
    ensure!(
        a.rented.is_none(),
        "a machine is rented already; continue with it or stop it"
    );
    // Everything that can be wrong here is found before it costs anything.
    let lessons = Lessons::from_corrections(home, worker)?;
    let old = workers::active(home, worker)?;
    store.verify(&old.model)?;
    let secret = secret()?;
    let r = Rented {
        name: format!("langrad-{}", &secret[..12]),
        id: None,
        // Its first letters are in the name, so the rest is what counts.
        secret: secret[12..].into(),
        worker: worker.into(),
        gpu: offer.name.clone(),
        price: offer.price,
        since: now(),
        minutes,
    };
    // Checks again that these may be used, and notes that they were.
    let run = home.join(format!("workers/{worker}/teach-{}", r.name));
    let run = std::path::absolute(run)?.display().to_string();
    Corrections::open(home)?.record_use(&run, &lessons.corrections)?;
    a.rented = Some(r.clone());
    save(home, &a)?;
    let runpod = Runpod::new(&a);
    let made = match runpod.send("POST", "/pods", Some(&order(&a, &r, &offer.id))) {
        Ok((200..=299, v)) => Ok(v),
        Ok((status, v)) if status < 500 => {
            // Surely nothing was rented.
            a.rented = None;
            save(home, &a)?;
            return Err(refused(status, &v));
        }
        Ok((status, v)) => Err(refused(status, &v)),
        Err(e) => Err(e),
    };
    let right = made.and_then(|v| {
        let id = v["id"].as_str().context("Runpod named no machine")?;
        ensure!(
            !id.is_empty() && id.len() < 64 && id.bytes().all(|b| b.is_ascii_alphanumeric()),
            "Runpod named no usable machine"
        );
        // Kept first of all, so that it can be stopped whatever comes next.
        a.rented.as_mut().context("just set")?.id = Some(id.into());
        save(home, &a)?;
        if let Some(cost) = v["cost"].as_f64() {
            ensure!(
                cost <= offer.price * 1.02,
                "the machine costs ${cost} an hour and not ${}",
                offer.price
            );
        }
        Ok(())
    });
    right.map_err(|e| ended(home, e))
}

/// End the machine after something went wrong, and say so if that fails too.
fn ended(home: &Path, why: anyhow::Error) -> anyhow::Error {
    match stop(home) {
        Ok(_) => why.context("the rented machine was ended"),
        Err(e) => why.context(format!(
            "THE RENTED MACHINE MAY STILL RUN AND COST MONEY ({e:#}). \
             Try `langrad gpu stop`, or end it at https://console.runpod.io/pods"
        )),
    }
}

/// End the machine; what it cost, at most, in dollars.
pub fn stop(home: &Path) -> Result<f64> {
    let mut a = account(home)?;
    let r = a.rented.clone().context("no machine is rented")?;
    Runpod::new(&a).end(&r)?;
    a.rented = None;
    save(home, &a)?;
    Ok(r.cost())
}

// ---- the work on it

struct There {
    at: String,
    secret: String,
    /// For parts of files
    agent: ureq::Agent,
    /// For asking how it is: a silent machine must not keep one from stopping
    quick: ureq::Agent,
}

impl There {
    fn ask(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
    ) -> Result<ureq::http::Response<ureq::Body>> {
        let q = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}/{path}", self.at))
            .header("Authorization", format!("Bearer {}", self.secret))
            .body(body)?;
        let agent = if path == "state" {
            &self.quick
        } else {
            &self.agent
        };
        Ok(agent.run(q)?)
    }

    fn json(&self, method: &str, path: &str, body: &[u8]) -> Result<Value> {
        let mut reply = self.ask(method, path, body)?;
        let status = reply.status().as_u16();
        let raw = reply
            .body_mut()
            .with_config()
            .limit(8 << 20)
            .read_to_vec()?;
        let v: Value = serde_json::from_slice(&raw).unwrap_or_default();
        if status == 200 && v.is_object() {
            return Ok(v);
        }
        bail!(
            "the machine answers {status} {}",
            v["error"].as_str().unwrap_or_default()
        )
    }

    /// The network between may fail for a moment.
    fn again(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        stop: &dyn Fn() -> bool,
    ) -> Result<Value> {
        let mut last = None;
        for wait in [0, 2, 5, 10, 20] {
            for _ in 0..wait * 2 {
                ensure!(!stop(), "stopped");
                std::thread::sleep(Duration::from_millis(500));
            }
            match self.json(method, path, body) {
                Ok(v) => return Ok(v),
                Err(e) => last = Some(e),
            }
        }
        Err(last.context("not asked")?)
    }
}

/// Do the work on the rented machine, from wherever it is now, and end it.
/// `say` hears how far it is. If `stop` says so, the machine ends at once.
pub fn follow(
    home: &Path,
    store: &Store,
    pause: Duration,
    say: &dyn Fn(Value),
    stop_now: &dyn Fn() -> bool,
) -> Result<Value> {
    let a = account(home)?;
    let r = a.rented.clone().context("no machine is rented")?;
    let done = on_it(home, store, &a, &r, pause, say, stop_now);
    match done {
        Ok(mut v) => {
            v["spent"] = json!(r.cost());
            // What was learned is safe by now.
            if let Err(e) = stop(home) {
                v["still_running"] = json!(format!("{e:#}"));
            }
            Ok(v)
        }
        Err(e) => Err(ended(home, e)),
    }
}

fn on_it(
    home: &Path,
    store: &Store,
    a: &Account,
    r: &Rented,
    pause: Duration,
    say: &dyn Fn(Value),
    stop_now: &dyn Fn() -> bool,
) -> Result<Value> {
    let runpod = Runpod::new(a);
    let id = r.id.as_deref().context("the machine was never named")?;
    let there = There {
        at: a.machine.replace("{id}", id),
        secret: r.secret.clone(),
        agent: agent(300),
        quick: agent(10),
    };
    let tell = |mut v: Value| {
        v["spent"] = json!(r.cost());
        say(v);
    };
    let alive = || -> Result<()> {
        // Runpod itself may fail to answer for a moment.
        let Ok(pod) = runpod.pod(id) else {
            return Ok(());
        };
        let status = pod.as_ref().and_then(|p| p["status"].as_str());
        ensure!(
            pod.is_some() && !matches!(status, Some("EXITED" | "TERMINATED" | "FAILED")),
            "the machine has ended by itself: its time was over, or it could not start"
        );
        Ok(())
    };
    let wait = || -> Result<()> {
        let until = Instant::now() + pause;
        while Instant::now() < until {
            ensure!(!stop_now(), "stopped");
            std::thread::sleep(Duration::from_millis(200).min(pause));
        }
        Ok(())
    };
    let begun = Instant::now();
    let mut state = loop {
        tell(json!({"phase": "starting"}));
        if let Ok(v) = there.json("GET", "state", &[]) {
            break v;
        }
        alive()?;
        ensure!(begun.elapsed() < START, "the machine did not start in time");
        wait()?;
    };
    let old = workers::active(home, &r.worker)?;
    if state["phase"] == "waiting" {
        let m = manifest(store, &old.model)?;
        let dir = store.path(&old.model)?;
        let public = m.is_public();
        let mut files = Vec::new();
        if !public {
            files.extend(m.files.iter().map(|f| (f.path.clone(), dir.join(&f.path))));
        }
        if let Some(before) = &old.adapter {
            files.push((BEFORE.into(), before.clone()));
        }
        let sizes = files.iter().map(|(_, p)| Ok(p.metadata()?.len()));
        let total: u64 = sizes.collect::<Result<Vec<_>>>()?.iter().sum();
        let mut sent = 0;
        let mut part = vec![0; PART];
        for (name, path) in &files {
            let mut f = fs::File::open(path)?;
            let long = f.metadata()?.len();
            let mut at = state["here"][name].as_u64().unwrap_or(0).min(long);
            f.seek(SeekFrom::Start(at))?;
            while at < long {
                ensure!(!stop_now(), "stopped");
                tell(json!({"phase": "sending", "sent": sent + at, "total": total}));
                let n = usize::try_from(long - at)?.min(PART);
                f.read_exact(&mut part[..n])?;
                there.again("PUT", &format!("part/{name}/{at}"), &part[..n], stop_now)?;
                at += n as u64;
            }
            sent += long;
        }
        let lessons = Lessons::from_corrections(home, &r.worker)?;
        let task = Task {
            manifest: m,
            public,
            before: old.adapter.is_some(),
            pairs: lessons.pairs,
            unseen: lessons.unseen,
        };
        // The way to a machine that has just started is not steady yet: it
        // may answer one question and not the next. So this is tried again.
        // If only the answer got lost, the machine is no longer waiting.
        let task = serde_json::to_vec(&task)?;
        let mut tries = 0;
        while let Err(e) = there.json("POST", "start", &task) {
            tries += 1;
            wait()?;
            let v = there.again("GET", "state", &[], stop_now)?;
            if v["phase"] != "waiting" {
                break;
            }
            if tries == START_TRIES {
                return Err(e.context("the machine did not take the work"));
            }
        }
    }
    loop {
        match there.json("GET", "state", &[]) {
            Ok(v) => state = v,
            Err(_) => alive()?,
        }
        match state["phase"].as_str() {
            Some("done") => break,
            Some("failed") => bail!(
                "teaching failed on the machine: {}",
                state["error"].as_str().unwrap_or("no reason given")
            ),
            _ => tell(state.clone()),
        }
        wait()?;
    }
    tell(json!({"phase": "fetching"}));
    let size = state["size"].as_u64().context("no size")?;
    ensure!(size < 4 << 30, "what came out is too large");
    let folder = home.join(format!("workers/{}/{}", r.worker, r.name));
    fs::create_dir_all(&folder)?;
    let kept = (|| {
        let file = folder.join("trained.safetensors");
        let mut tries = 0;
        loop {
            tries += 1;
            let got = there.ask("GET", "trained", &[]).and_then(|reply| {
                let mut raw = Vec::new();
                let body = reply.into_body().into_reader();
                body.take(size + 1).read_to_end(&mut raw)?;
                let digest = format!("{:x}", Sha256::digest(&raw));
                ensure!(state["sha256"] == json!(digest), "it did not arrive whole");
                Ok(raw)
            });
            match got {
                Ok(raw) => break private_file(&file, true)?.write_all(&raw)?,
                Err(e) if tries == 3 => return Err(e.context("fetching what was learned")),
                Err(_) => wait()?,
            }
        }
        // It must fit the model here, whatever the machine sent.
        Adapter::load(&file, &Config::load(&store.path(&old.model)?)?)?;
        let mut result = state.clone();
        if let Some(v) = result.as_object_mut() {
            for k in ["phase", "here", "sha256", "size"] {
                v.remove(k);
            }
        }
        teach::keep_for(home, &r.worker, old.number, &file, result)
    })();
    let _ = fs::remove_dir_all(&folder);
    kept
}

// ---- in the window

/// The work goes on in the background while the person does other things.
#[derive(Default)]
pub struct Background {
    news: std::sync::Mutex<Value>,
    busy: AtomicBool,
    stop: AtomicBool,
}

impl Background {
    pub fn news(&self) -> Value {
        json!({"busy": self.busy.load(Ordering::SeqCst),
               "last": *self.news.lock().expect("not poisoned")})
    }

    fn set(&self, v: Value) {
        *self.news.lock().expect("not poisoned") = v;
    }

    /// Rent what was agreed to, or go on with what is rented.
    pub fn start(
        self: &std::sync::Arc<Self>,
        home: &Path,
        new: Option<(String, Offer, u64)>,
    ) -> Result<()> {
        ensure!(
            !self.busy.swap(true, Ordering::SeqCst),
            "this is already going"
        );
        self.stop.store(false, Ordering::SeqCst);
        self.set(json!({"phase": "renting"}));
        let (me, home) = (self.clone(), home.to_path_buf());
        std::thread::spawn(move || {
            let store = Store::new(&home);
            let work = || -> Result<Value> {
                if let Some((worker, offer, minutes)) = &new {
                    rent(&home, &store, worker, offer, *minutes)?;
                }
                let stop = || me.stop.load(Ordering::SeqCst);
                follow(&home, &store, Duration::from_secs(4), &|v| me.set(v), &stop)
            };
            me.set(work().unwrap_or_else(|e| json!({"error": format!("{e:#}")})));
            me.busy.store(false, Ordering::SeqCst);
        });
        Ok(())
    }

    pub fn end(&self, home: &Path) -> Result<()> {
        if self.busy.load(Ordering::SeqCst) {
            self.stop.store(true, Ordering::SeqCst);
            return Ok(());
        }
        let spent = stop(home)?;
        self.set(json!({"ended": true, "spent": spent}));
        Ok(())
    }
}

/// The offer a person agreed to, if it still costs no more than they saw.
pub fn agreed(home: &Path, store: &Store, worker: &str, id: &str, price: f64) -> Result<Offer> {
    let mut all = list(home, store, Some(worker))?.into_iter();
    let o = all
        .find(|o| o.id == id)
        .context("this card is no longer free; choose another")?;
    ensure!(
        o.price <= price,
        "it now costs ${} an hour; look at it again",
        o.price
    );
    Ok(o)
}

// ---- in the terminal

fn step(v: &Value) -> String {
    let spent = v["spent"].as_f64().unwrap_or(0.0);
    let what = match v["phase"].as_str().unwrap_or_default() {
        "starting" => "the machine starts".into(),
        "sending" => format!(
            "sending the model: {} of {} MB",
            v["sent"].as_u64().unwrap_or(0) >> 20,
            v["total"].as_u64().unwrap_or(0) >> 20
        ),
        "model" => "the machine gets the model".into(),
        "learning" if v["checking"] == json!(true) => "checking what it learned".into(),
        "learning" => format!("learning: round {} of at most {}", v["update"], v["most"]),
        _ => "fetching what it learned".to_string(),
    };
    format!("{what} (${spent:.2} so far)")
}

pub fn run(home: &Path, store: &Store, command: Command, as_json: bool) -> Result<()> {
    let watch = |home: &Path| -> Result<()> {
        let last = std::cell::RefCell::new(String::new());
        let say = |v: Value| {
            let line = step(&v);
            if *last.borrow() != line {
                eprintln!("{line}");
                *last.borrow_mut() = line;
            }
        };
        let r = follow(home, store, Duration::from_secs(5), &say, &|| false)?;
        if as_json {
            println!("{r}");
        } else {
            teach::tell(&r);
            println!(
                "\nIt cost about ${:.2}.",
                r["spent"].as_f64().unwrap_or(0.0)
            );
        }
        if let Some(why) = r["still_running"].as_str() {
            bail!("the machine could not be ended ({why}); run `langrad gpu stop`");
        }
        Ok(())
    };
    match command {
        Command::Connect => {
            if std::io::stdin().is_terminal() {
                eprintln!(
                    "Make a key at https://console.runpod.io/user/settings and paste it here:"
                );
            }
            let mut key = String::new();
            std::io::stdin().lock().read_line(&mut key)?;
            connect(home, &key)?;
            println!("connected; the key stays on this computer");
        }
        Command::Disconnect => {
            disconnect(home)?;
            println!("the key is erased here; to end it for good, erase it at Runpod too");
        }
        Command::List { worker } => {
            let all = list(home, store, worker.as_deref())?;
            if as_json {
                println!("{}", json!(all));
            } else {
                for o in all {
                    println!("{:<18} {:>3} GB  ${:.2} an hour", o.name, o.memory, o.price);
                }
            }
        }
        Command::Teach {
            worker,
            gpu,
            minutes,
            yes,
        } => {
            let all = list(home, store, Some(&worker))?;
            let offer = match &gpu {
                Some(g) => all
                    .iter()
                    .find(|o| o.name.eq_ignore_ascii_case(g) || o.id == *g),
                None => all.first(),
            };
            let offer = offer.context("this card is not free or too small; see `gpu list`")?;
            let most = offer.price * minutes as f64 / 60.0;
            eprintln!(
                "Rent {} for ${:.2} an hour from Runpod, for at most {minutes} minutes: ${most:.2} at most, \
                 paid from your balance there.\n\
                 The model and everything {worker} may learn from are sent to that machine, and erased with it.",
                offer.name, offer.price
            );
            if !yes {
                ensure!(
                    std::io::stdin().is_terminal(),
                    "say --yes to rent without being asked"
                );
                eprint!("Rent it? [y/N] ");
                let mut said = String::new();
                std::io::stdin().lock().read_line(&mut said)?;
                ensure!(said.trim().eq_ignore_ascii_case("y"), "nothing was rented");
            }
            rent(home, store, &worker, offer, minutes)?;
            eprintln!(
                "If you close this, the machine goes on: `langrad gpu continue` fetches the result, \
                 `langrad gpu stop` ends it."
            );
            watch(home)?;
        }
        Command::Continue => watch(home)?,
        Command::Stop => println!("the machine is ended; it cost about ${:.2}", stop(home)?),
        Command::Machine { minutes, device } => machine::run(home, minutes, device)?,
    }
    Ok(())
}

#[cfg(test)]
mod tests;

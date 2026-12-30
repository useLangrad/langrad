//! The market from this computer: find a trained worker, add it to one's own,
//! hand in one's own, and see what it earned. What costs money, and every
//! decision about others' work, is done by the person on the website.

use crate::{
    adult::{self, Kind},
    chatting::clean,
    corrections::private_file,
    download::Fetch,
    exam, own,
    own::Say,
    workers,
};
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use engine::{
    Chat, Config, Device,
    adapter::Adapter,
    store::{Manifest, Store},
};
use eval::skills;
use learn::{Corrections, remove_secrets, versions::Workers};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, IsTerminal, Read, Write},
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

/// As on the market
const BIGGEST: u64 = 256 << 20;
const MILLION: i64 = 1_000_000;
const QUESTIONS: &str = include_str!("../../../fixtures/other-skills.jsonl");

#[derive(Subcommand)]
pub enum Command {
    /// Choose the market to use, such as https://market.example.org
    Use { site: String },
    /// Connect this computer to your account there. You allow it on the website.
    Connect {
        /// Only print the address
        #[arg(long)]
        no_open: bool,
    },
    /// End the connection of this computer
    Disconnect,
    /// Look for trained workers
    Search {
        #[arg(default_value = "")]
        words: String,
    },
    /// Add a worker to your own: a free one, or one you bought on the website
    Get {
        /// Such as mira/rust-helper, or mira/rust-helper@v2 for one version
        id: String,
        /// How to call it here
        #[arg(long = "as")]
        name: Option<String>,
    },
    /// Hand in the version of a worker that you use, for review and sale
    Publish(PublishArgs),
    /// Your work there, what it earned, and what you have a licence for
    Mine,
    /// Which level the tokens in your wallet give, and what it brings. Only
    /// looks: nothing is locked, spent or claimed.
    Holder,
    /// For reviewers: test a version that waits for review, on this computer
    Check {
        version: i64,
        /// Also ask this, with and without what it learned
        #[arg(long)]
        ask: Vec<String>,
        /// auto, cpu or gpu
        #[arg(long, default_value = "auto")]
        device: Device,
    },
}

#[derive(Args)]
pub struct PublishArgs {
    worker: String,
    /// Its name on the market: small letters, digits and -
    #[arg(long)]
    name: String,
    /// What it does, and how you tested it
    #[arg(long)]
    about: String,
    /// What others may do with it
    #[arg(long)]
    terms: String,
    /// In dollars, such as 4.50; 0 is free
    #[arg(long, default_value = "0")]
    price: String,
    /// A licence lasts so many days; without it, for ever
    #[arg(long)]
    days: Option<i64>,
    /// The licence also covers work for money
    #[arg(long)]
    commercial: bool,
    /// Do not ask before handing it in
    #[arg(long)]
    yes: bool,
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    device: Device,
}

// ---- the website

#[derive(Serialize, Deserialize, Default, Clone)]
struct Account {
    site: String,
    /// The secret of this computer, once it is connected
    #[serde(default)]
    app: Option<String>,
}

fn account(home: &Path) -> Result<Account> {
    match fs::read(home.join("market.json")) {
        Ok(raw) => serde_json::from_slice(&raw).context("market.json"),
        Err(_) => Ok(Account::default()),
    }
}

fn save(home: &Path, name: &str, v: &impl Serialize) -> Result<()> {
    // Written beside it first, so that a crash leaves the old one.
    let new = home.join(format!("{name}.new"));
    private_file(&new, true)?.write_all(&serde_json::to_vec_pretty(v)?)?;
    Ok(fs::rename(new, home.join(name))?)
}

/// An address without a path. Without https only on this computer, for tests.
fn site_of(text: &str) -> Result<String> {
    static HOST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(https://[a-z0-9]([a-z0-9.-]*[a-z0-9])?|http://(127\.0\.0\.1|localhost))(:[0-9]{1,5})?$")
            .expect("fixed pattern")
    });
    let site = text.trim().trim_end_matches('/').to_lowercase();
    ensure!(
        HOST.is_match(&site),
        "give the address of the market, such as https://market.example.org"
    );
    Ok(site)
}

/// The chosen market; empty if none is
pub fn site(home: &Path) -> Result<String> {
    Ok(account(home)?.site)
}

pub fn connected(home: &Path) -> Result<bool> {
    Ok(account(home)?.app.is_some())
}

pub fn choose(home: &Path, text: &str) -> Result<String> {
    let site = site_of(text)?;
    let old = account(home)?;
    // The secret of one market is never sent to another.
    if old.site != site {
        ensure!(
            old.app.is_none(),
            "this computer is connected to {}; disconnect it first",
            old.site
        );
        let new = Account {
            site: site.clone(),
            app: None,
        };
        save(home, "market.json", &new)?;
    }
    Ok(site)
}

struct Site {
    at: Account,
    agent: ureq::Agent,
}

impl Site {
    fn open(home: &Path) -> Result<Self> {
        let at = account(home)?;
        ensure!(
            !at.site.is_empty(),
            "no market is chosen yet: `langrad market use ADDRESS`"
        );
        // It may not send the secret on to another address.
        let agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(120)))
            .build()
            .into();
        Ok(Self { at, agent })
    }

    fn connected(home: &Path) -> Result<Self> {
        let s = Self::open(home)?;
        ensure!(
            s.at.app.is_some(),
            "connect this computer to the market first: `langrad market connect`"
        );
        Ok(s)
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/{path}", self.at.site)
    }

    fn read(&self, reply: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value> {
        let mut reply = reply.with_context(|| format!("{} does not answer", self.at.site))?;
        let status = reply.status().as_u16();
        let body = reply.body_mut().with_config().limit(8 << 20);
        let v: Value = serde_json::from_slice(&body.read_to_vec()?).unwrap_or_default();
        if status != 200 {
            let why = v["text"].as_str().map(clean);
            bail!(why.unwrap_or_else(|| format!("{} answers with error {status}", self.at.site)));
        }
        Ok(v)
    }

    fn get(&self, path: &str) -> Result<Value> {
        let mut q = self.agent.get(self.url(path));
        if let Some(app) = &self.at.app {
            q = q.header("Authorization", format!("Bearer {app}"));
        }
        self.read(q.call())
    }

    fn post(&self, path: &str, v: &Value) -> Result<Value> {
        let mut q = self.agent.post(self.url(path));
        if let Some(app) = &self.at.app {
            q = q.header("Authorization", format!("Bearer {app}"));
        }
        self.read(q.send(v.to_string()))
    }

    fn hand_in(&self, digest: &str, file: &Path) -> Result<()> {
        let app = self.at.app.as_deref().unwrap_or_default();
        let q = self
            .agent
            .put(self.url(&format!("file/{digest}")))
            .header("Authorization", format!("Bearer {app}"));
        self.read(q.send(fs::File::open(file)?)).map(drop)
    }

    /// Fetch a trained file. It is kept only if it is exactly the named one.
    fn fetch(&self, query: &str, digest: &str, to: &Path) -> Result<()> {
        let app = self.at.app.as_deref().unwrap_or_default();
        let q = self.agent.get(self.url(&format!("file?{query}")));
        let reply = q.header("Authorization", format!("Bearer {app}")).call();
        if !matches!(&reply, Ok(r) if r.status() == 200) {
            self.read(reply)?;
            bail!("the market did not send the file");
        }
        let mut raw = Vec::new();
        reply?
            .into_body()
            .into_reader()
            .take(BIGGEST + 1)
            .read_to_end(&mut raw)?;
        ensure!(
            format!("{:x}", Sha256::digest(&raw)) == digest,
            "the file from the market is not the one it names; it was not used"
        );
        Ok(private_file(to, true)?.write_all(&raw)?)
    }
}

// ---- connecting

/// What a person compares and allows on the website
pub struct Link {
    pub code: String,
    pub page: String,
    secret: String,
    pub seconds: u64,
}

pub fn start_link(home: &Path) -> Result<Link> {
    let s = Site::open(home)?;
    ensure!(s.at.app.is_none(), "this computer is already connected");
    let what = format!("Langrad on {}", std::env::consts::OS);
    let v = s.post("link/start", &json!({ "name": what }))?;
    let code = v["code"].as_str().unwrap_or_default().to_string();
    // It becomes part of an address that is opened.
    ensure!(
        !code.is_empty()
            && code.len() <= 20
            && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "the market gave no code"
    );
    Ok(Link {
        page: format!("{}/?link={code}", s.at.site),
        code,
        secret: v["secret"].as_str().unwrap_or_default().into(),
        seconds: v["seconds"].as_u64().unwrap_or(0).min(3600),
    })
}

/// Whether the person has allowed it by now
pub fn finish_link(home: &Path, link: &Link) -> Result<bool> {
    let s = Site::open(home)?;
    ensure!(
        link.page.starts_with(&format!("{}/", s.at.site)),
        "another market was chosen meanwhile; start again"
    );
    let v = s.post("link/finish", &json!({ "secret": link.secret }))?;
    let Some(app) = v["app"].as_str() else {
        return Ok(false);
    };
    ensure!(
        !app.is_empty() && app.bytes().all(|b| b.is_ascii_graphic()),
        "the market gave no usable answer"
    );
    let at = Account {
        app: Some(app.into()),
        ..s.at
    };
    save(home, "market.json", &at)?;
    Ok(true)
}

/// Forget the secret here in any case; whether the market heard of it too.
pub fn disconnect(home: &Path) -> Result<bool> {
    let s = Site::connected(home)?;
    let told = s.post("link/leave", &json!({})).is_ok();
    let at = Account { app: None, ..s.at };
    save(home, "market.json", &at)?;
    Ok(told)
}

// ---- what came from the market

/// A version of a worker here that belongs to a licence there
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Held {
    worker: String,
    number: i64,
    /// `creator/name@v3`
    id: String,
    licence: i64,
    /// `None` is for ever
    until: Option<i64>,
    blocked: bool,
}

const HELD: &str = "market-workers.json";

fn held(home: &Path) -> Result<Vec<Held>> {
    match fs::read(home.join(HELD)) {
        Ok(raw) => serde_json::from_slice(&raw).context(HELD),
        Err(_) => Ok(Vec::new()),
    }
}

/// Refuse a version whose licence has ended or that was blocked. It is known
/// from the last look at the market; nothing is sent here.
pub fn may_run(home: &Path, worker: &str, number: i64) -> Result<()> {
    let all = held(home)?;
    let of = |h: &&Held| h.worker == worker && h.number == number;
    let Some(h) = all.iter().find(of) else {
        return Ok(());
    };
    ensure!(
        !h.blocked,
        "{} was blocked on the market because it is not safe; `langrad undo {worker}` stops using it",
        h.id
    );
    ensure!(
        h.until
            .is_none_or(|u| learn::now().is_ok_and(|now| now < u)),
        "the licence of {} has ended; get it again or use `langrad undo {worker}`",
        h.id
    );
    Ok(())
}

/// Take over from the market which licences ended, were renewed or blocked.
fn refresh(home: &Path, me: &Value) -> Result<()> {
    let mut all = held(home)?;
    for h in &mut all {
        let licences = me["licences"].as_array().into_iter().flatten();
        if let Some(l) = licences.into_iter().find(|l| l["id"] == h.licence) {
            h.until = l["until"].as_i64();
            h.blocked = l["state"] == "blocked";
        }
    }
    if !all.is_empty() {
        save(home, HELD, &all)?;
    }
    Ok(())
}

// ---- finding and adding

pub fn search(home: &Path, words: &str) -> Result<Value> {
    let words: String = words.bytes().take(200).fold(String::new(), |mut all, b| {
        all.push_str(&format!("%{b:02X}"));
        all
    });
    Site::open(home)?.get(&format!("workers?q={words}"))
}

/// The account there. Also takes over what changed about licences.
pub fn me(home: &Path) -> Result<Value> {
    let me = Site::connected(home)?.get("me")?;
    refresh(home, &me)?;
    Ok(me)
}

/// The level of the person's wallet, read by the market from the chain
pub fn holder(home: &Path) -> Result<Value> {
    Site::connected(home)?.get("holder")
}

/// Billionths of a token as people write them
fn tokens(v: &Value) -> String {
    let n = v.as_i64().unwrap_or(0);
    let rest = format!("{:09}", n % 1_000_000_000);
    match rest.trim_end_matches('0') {
        "" => format!("{}", n / 1_000_000_000),
        rest => format!("{}.{rest}", n / 1_000_000_000),
    }
}

fn text<'a>(v: &'a Value, name: &str) -> &'a str {
    v[name].as_str().unwrap_or_default()
}

/// Whether `id`, with or without its version, means this one
fn means(id: &str, one: &str) -> bool {
    id == one || one.rsplit_once("@v").is_some_and(|(name, _)| name == id)
}

/// Name, licence and size of the base model that a worker needs but that is
/// not here yet
fn missing(store: &Store, m: &Manifest) -> Result<Option<Value>> {
    if store.list()?.iter().any(|x| x.same_model(m)) {
        return Ok(None);
    }
    let bytes: u64 = m.files.iter().map(|f| f.size).sum();
    Ok(Some(
        json!({"name": m.name, "license": m.license, "bytes": bytes}),
    ))
}

fn base(site: &Site, version: i64) -> Result<Manifest> {
    let m: Manifest = serde_json::from_value(site.get(&format!("base?version={version}"))?)
        .context("the market does not say which model this was trained on")?;
    m.check()?;
    ensure!(
        m.is_public(),
        "the base model is at a place that Langrad does not know"
    );
    ensure!(
        adult::kind(&m.name) == Kind::Usual,
        "workers on uncensored models or models for adults are not taken from the market"
    );
    Ok(m)
}

/// Install the base model unless the same one is here under any name.
fn need(store: &Store, fetch: Fetch, mut m: Manifest, say: Say) -> Result<String> {
    if let Some(here) = store.list()?.into_iter().find(|x| x.same_model(&m)) {
        return Ok(here.name);
    }
    if store.path(&m.name).is_ok() {
        // Another model has this name here.
        let weights = m.files.iter().find(|f| f.path.ends_with(".safetensors"));
        let weights = weights.context("the base model has no weights")?;
        m.name = format!("{}-{}", m.name, weights.sha256.get(..8).unwrap_or("other"));
    }
    say(json!({"base": m.name}))?;
    own::install(store, &m, say, |f| fetch(&m, f))?;
    Ok(m.name)
}

/// Add a worker from the market: its licence, its base model and its file.
pub fn get(home: &Path, fetch: Fetch, id: &str, name: Option<&str>, say: Say) -> Result<Value> {
    let site = Site::connected(home)?;
    let mine = site.get("me")?;
    refresh(home, &mine)?;
    let now = learn::now()?;
    let good = |l: &&Value| {
        means(id, text(l, "worker"))
            && l["state"] != "blocked"
            && l["until"].as_i64().is_none_or(|u| now < u)
            && l["kind"] != "api"
    };
    let licences = mine["licences"].as_array().cloned().unwrap_or_default();
    // The newest first, as the market lists them
    let licence = match licences.iter().find(good) {
        Some(l) => l.clone(),
        None => free(home, &site, id)?,
    };
    let (full, digest) = (text(&licence, "worker"), text(&licence, "digest"));
    let number = |k: &str| licence[k].as_i64().context("the market gave no licence");
    let (version, licence_id) = (number("version")?, number("id")?);

    let store = Store::new(home);
    let model = need(&store, fetch, base(&site, version)?, say)?;
    say(json!({"worker": full}))?;
    let file = home.join(format!("market-{}.partial", std::process::id()));
    let result = (|| {
        site.fetch(&format!("licence={licence_id}"), digest, &file)?;
        Adapter::load(&file, &Config::load(&store.path(&model)?)?)
            .context("this worker does not fit its base model")?;
        let mut db = Workers::open(home)?;
        let mut all = held(home)?;
        let listing = |id: &str| id.rsplit_once('@').map(|(n, _)| n.to_string());
        let short = listing(full).unwrap_or_default();
        let short = short.split('/').next_back().unwrap_or("worker").to_string();
        let names = db.names()?;
        // A new version joins the worker that has the older ones.
        let same = |n: &String| {
            all.iter()
                .any(|h| h.worker == *n && listing(&h.id) == listing(full))
                && db.model(n).is_ok_and(|m| m == model)
        };
        let worker = match name {
            Some(n) if names.iter().any(|x| x == n) => {
                ensure!(
                    same(&n.to_string()),
                    "you already have another worker named {n}"
                );
                n.to_string()
            }
            Some(n) => n.to_string(),
            None => names.iter().find(|n| same(n)).cloned().unwrap_or_else(|| {
                (1..)
                    .map(|i| {
                        if i == 1 {
                            short.clone()
                        } else {
                            format!("{short}-{i}")
                        }
                    })
                    .find(|n| !names.contains(n))
                    .expect("there is always a free number")
            }),
        };
        if !names.contains(&worker) {
            db.create(&worker, &model)?;
        }
        let there = db.versions(&worker)?;
        let old = there.iter().find(|v| v.sha256 == digest && !v.rejected);
        let number = match old {
            Some(v) => v.number,
            None => db.add(&worker, &file, &format!("from the market: {full}"))?,
        };
        // Noted before it is used, so that its licence always counts.
        all.retain(|h| !(h.worker == worker && h.number == number));
        all.push(Held {
            worker: worker.clone(),
            number,
            id: full.into(),
            licence: licence_id,
            until: licence["until"].as_i64(),
            blocked: false,
        });
        save(home, HELD, &all)?;
        if db.active(&worker)?.number != number {
            db.keep(&worker, number)?;
        }
        Ok(json!({"done": true, "worker": worker, "version": number, "id": full, "model": model}))
    })();
    let _ = fs::remove_file(&file);
    result
}

/// Take the free licence of a worker, or say where to buy it.
fn free(home: &Path, site: &Site, id: &str) -> Result<Value> {
    let name = id.rsplit_once("@v").map_or(id, |(n, _)| n);
    let all = search(home, name)?;
    let found = all.as_array().into_iter().flatten();
    let found = found
        .into_iter()
        .find(|w| means(id, text(w, "id")))
        .with_context(|| format!("there is no worker {id} on the market"))?;
    let offers = found["offers"].as_array().context("nobody can get it")?;
    let offer = offers
        .iter()
        .find(|o| o["price"] == 0 && o["kind"] != "api");
    let Some(offer) = offer else {
        ensure!(!offers.is_empty(), "its creator does not offer {id} yet");
        bail!(
            "{id} costs money. Buy it at {} and then get it here",
            site.at.site
        );
    };
    let mut seed = [0; 16];
    getrandom::fill(&mut seed).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    let key: String = seed.iter().map(|b| format!("{b:02x}")).collect();
    let buy = json!({"offer": offer["id"], "price": 0, "renew": false, "key": key});
    let licence = site.post("buy", &buy)?["licence"].clone();
    let me = site.get("me")?;
    let all = me["licences"].as_array().cloned().unwrap_or_default();
    all.into_iter()
        .find(|l| l["id"] == licence)
        .context("the market gave no licence")
}

/// What `get` would have to download first, to be shown before
pub fn needs(home: &Path, version: i64) -> Result<Value> {
    let m = base(&Site::open(home)?, version)?;
    Ok(json!({"missing": missing(&Store::new(home), &m)?}))
}

// ---- testing

/// Right answers to the general questions, without and with what was learned
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Tests {
    /// Which questions: other questions have another name.
    pub suite: String,
    pub total: usize,
    pub before: usize,
    pub after: usize,
}

struct Tester<'a> {
    model: PathBuf,
    adapter: &'a Path,
    device: Device,
    say: Say<'a>,
}

impl Tester<'_> {
    /// The general questions, and what it says to `extra` without and with.
    fn run(&self, extra: &[String]) -> Result<(Tests, Vec<[String; 2]>)> {
        let questions = skills::questions();
        let mut counts = [0; 2];
        let mut answers = vec![[String::new(), String::new()]; extra.len()];
        for (at, adapter) in [None, Some(self.adapter)].into_iter().enumerate() {
            let mut chat = Chat::load(&self.model, self.device, 2048, adapter)?;
            let (mut right, mut failed) = (Vec::new(), None);
            let mut asked = 0;
            exam::general(&mut chat, &questions, &mut right, || {
                let percent = (at * questions.len() + asked) * 50 / questions.len();
                asked += 1;
                failed = (self.say)(json!({ "testing": percent })).err();
                failed.is_some().then(|| "stopped".into())
            })?;
            if let Some(e) = failed {
                return Err(e);
            }
            counts[at] = right.iter().filter(|r| **r).count();
            for (i, q) in extra.iter().enumerate() {
                let go_on = |_: &str| ControlFlow::Continue(());
                answers[i][at] = chat.ask(q, 300, exam::GREEDY, go_on)?.text;
            }
        }
        let tests = Tests {
            suite: format!(
                "general-{}",
                &format!("{:x}", Sha256::digest(QUESTIONS))[..8]
            ),
            total: questions.len(),
            before: counts[0],
            after: counts[1],
        };
        Ok((tests, answers))
    }
}

// ---- handing in

/// Everything a person says yes to when handing in a worker
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Wanted {
    pub worker: String,
    /// On the market
    pub name: String,
    pub about: String,
    pub terms: String,
    /// In millionths of a dollar
    pub price: i64,
    pub days: Option<i64>,
    pub commercial: bool,
}

/// Something it learned from, as shown before handing in
#[derive(Serialize, Clone, Debug)]
pub struct Lesson {
    pub question: String,
    pub answer: String,
    /// Holds an address or a long number
    pub look: bool,
}

/// Looked at and tested, waiting for a yes
#[derive(Serialize, Clone, Debug)]
pub struct Ready {
    pub wanted: Wanted,
    pub site: String,
    pub number: i64,
    pub digest: String,
    pub base: Manifest,
    pub lessons: Vec<Lesson>,
    /// Corrections it learned from that are not here any more
    pub forgotten: usize,
    /// Langrad did not train this version, or does not remember it.
    pub unknown: bool,
    pub tests: Tests,
    /// What Langrad wrote down after the training, such as how much it learned
    pub note: String,
}

impl Ready {
    /// What the yes is bound to: any difference needs a new one.
    pub fn subject(&self) -> Result<String> {
        let all = serde_json::to_string(self)?;
        Ok(format!("market {:x}", Sha256::digest(all)))
    }
}

pub fn price(dollars: &str) -> Result<i64> {
    let bad = || format!("{dollars:?} is not a price in dollars, such as 4.50");
    let (whole, part) = dollars
        .trim()
        .split_once('.')
        .unwrap_or((dollars.trim(), ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    ensure!(
        (1..=6).contains(&whole.len()) && part.len() <= 2 && digits(whole) && digits(part),
        bad()
    );
    let cents: i64 = format!("{part:0<2}").parse().with_context(bad)?;
    Ok(whole.parse::<i64>()? * MILLION + cents * MILLION / 100)
}

/// `250000` as `0.25`
pub fn dollars(millionths: i64) -> String {
    let cents = millionths / (MILLION / 100);
    format!("{}.{:02}", cents / 100, cents % 100)
}

/// Look at everything about a worker that would leave this computer, and test
/// it. Nothing is sent.
pub fn prepare(home: &Path, w: Wanted, device: Device, say: Say) -> Result<Ready> {
    let site = Site::connected(home)?;
    let name = w.name.as_bytes();
    ensure!(
        (2..=40).contains(&name.len())
            && name
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-'),
        "its name on the market has 2 to 40 small letters, digits and -"
    );
    ensure!(
        !w.about.trim().is_empty() && !w.terms.trim().is_empty(),
        "say what it does and what others may do with it"
    );
    ensure!(
        w.days.is_none_or(|d| (1..=3660).contains(&d)),
        "the days of a licence are between 1 and 3660"
    );
    for text in [&w.about, &w.terms] {
        ensure!(
            remove_secrets(text).1 == 0,
            "a text for the market holds something that looks like a password or a key"
        );
    }
    let active = workers::active(home, &w.worker)?;
    let file = active.adapter.with_context(|| {
        format!(
            "{} has not learned anything yet, or you keep no version",
            w.worker
        )
    })?;
    ensure!(
        !held(home)?.iter().any(|h| h.worker == w.worker),
        "{} has a version from the market, which belongs to its creator",
        w.worker
    );
    ensure!(
        adult::kind(&active.model) == Kind::Usual,
        "a worker with an uncensored model or one for adults cannot be sold"
    );
    ensure!(
        file.metadata()?.len() <= BIGGEST,
        "its file is larger than 256 MB"
    );
    let store = Store::new(home);
    let model = store.path(&active.model)?;
    let base = Manifest::read(&model.join("manifest.json"))?;
    ensure!(
        base.is_public(),
        "others cannot get the model {}, so this worker would not run for them. Put the model \
         on Hugging Face, add it from there, and teach a worker on that one",
        base.name
    );
    ensure!(
        site.get("me")?["creator"].is_string(),
        "choose your name as a creator at {} first",
        site.at.site
    );

    let (lessons, forgotten, unknown) = lessons(home, &w.worker, active.number)?;
    let tester = Tester {
        model,
        adapter: &file,
        device,
        say,
    };
    let (tests, _) = tester.run(&[])?;
    let versions = Workers::open(home)?.versions(&w.worker)?;
    let version = versions.into_iter().find(|v| v.number == active.number);
    let version = version.context("its version is gone")?;
    Ok(Ready {
        wanted: w,
        site: site.at.site,
        number: active.number,
        digest: version.sha256,
        base,
        lessons,
        forgotten,
        unknown,
        tests,
        note: version.note,
    })
}

/// What a worker learned from. A secret in it stops everything.
fn lessons(home: &Path, worker: &str, number: i64) -> Result<(Vec<Lesson>, usize, bool)> {
    static PERSONAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[\w.+-]+@[\w-]+\.\w+|(\d[ .()/-]?){8,}|0x[0-9a-fA-F]{40}")
            .expect("fixed pattern")
    });
    let db = Corrections::open(home)?;
    // Runs inside the folder of a worker belong to it. One started by hand
    // somewhere else could be behind any version, so it counts as well.
    let own = |run: &str| {
        let folder = |p: Option<&Path>| p.and_then(|p| Some(p.file_name()?.to_str()?.to_string()));
        let parent = Path::new(run).parent();
        let inside = folder(parent.and_then(Path::parent)).as_deref() == Some("workers");
        !inside || folder(parent).as_deref() == Some(worker)
    };
    let (all, forgotten) = db.learned(own)?;
    let mut lessons = Vec::new();
    for c in all {
        ensure!(
            remove_secrets(&c.prompt).1 + remove_secrets(&c.right).1 == 0,
            "correction {} holds something that looks like a password or a key. Forget it and \
             teach the worker again",
            c.id
        );
        lessons.push(Lesson {
            look: PERSONAL.is_match(&c.prompt) || PERSONAL.is_match(&c.right),
            question: c.prompt,
            answer: c.right,
        });
    }
    // What needs a closer look comes first.
    lessons.sort_by_key(|l| !l.look);
    let versions = Workers::open(home)?.versions(worker)?;
    let note = versions.into_iter().find(|v| v.number == number);
    let by_us = note.is_some_and(|v| v.note.starts_with("taught, ") || v.note.starts_with("night"));
    let unknown = !by_us || (lessons.is_empty() && forgotten == 0);
    Ok((lessons, forgotten, unknown))
}

/// Hand in exactly what was looked at.
pub fn publish(home: &Path, r: &Ready, code: &str) -> Result<Value> {
    let (w, subject) = (&r.wanted, r.subject()?);
    let site = Site::connected(home)?;
    ensure!(
        site.at.site == r.site,
        "another market was chosen meanwhile"
    );
    let active = workers::active(home, &w.worker)?;
    let file = active.adapter.context("its version is gone")?;
    let detail = format!("version {} on the market {}", r.number, r.site);
    policy::Gate::open(home, &format!("sell {}", w.worker))?.act_approved(
        policy::Action::Publish,
        &detail,
        &subject,
        code,
        || {
            ensure!(
                active.number == r.number,
                "{} uses another version now; look at it again",
                w.worker
            );
            // After a broken connection the same hand-in goes on.
            let me = site.get("me")?;
            let work = me["work"].as_array().cloned().unwrap_or_default();
            let waits = work.iter().position(|v| {
                v["digest"] == r.digest
                    && v["state"] == "review"
                    && text(v, "id").contains(&format!("/{}@", w.name))
            });
            let version = match waits {
                Some(i) => {
                    ensure!(
                        me["uploaded"][i] != true,
                        "this version already waits for its review"
                    );
                    work[i]["version"].clone()
                }
                None => site.post(
                    "submit",
                    &json!({"name": w.name, "digest": r.digest, "about": w.about, "terms": w.terms,
                            "base": r.base, "tests": r.tests,
                            "offer": {"price": w.price, "days": w.days, "seats": 1,
                                      "kind": if w.commercial { "commercial" } else { "personal" }}}),
                )?["version"]
                    .clone(),
            };
            site.hand_in(&r.digest, &file)?;
            Ok(json!({"done": true, "version": version, "name": w.name, "site": r.site}))
        },
    )
}

// ---- reviewing

pub fn queue(home: &Path) -> Result<Value> {
    Site::connected(home)?.get("queue")
}

/// Test a waiting version independently of its creator, and tell the market.
pub fn check(
    home: &Path,
    fetch: Fetch,
    version: i64,
    ask: &[String],
    device: Device,
    say: Say,
) -> Result<Value> {
    let site = Site::connected(home)?;
    let queue = site.get("queue")?;
    let one = queue.as_array().into_iter().flatten();
    let one = one
        .into_iter()
        .find(|w| w["version"] == version)
        .with_context(|| format!("version {version} does not wait for you"))?;
    let digest = text(one, "digest");
    let store = Store::new(home);
    let model = store.path(&need(&store, fetch, base(&site, version)?, say)?)?;
    let file = home.join(format!("market-{}.partial", std::process::id()));
    let result = (|| {
        site.fetch(&format!("version={version}"), digest, &file)?;
        Adapter::load(&file, &Config::load(&model)?).context("it does not fit its base model")?;
        let tester = Tester {
            model,
            adapter: &file,
            device,
            say,
        };
        let (tests, answers) = tester.run(ask)?;
        site.post(
            "checked",
            &json!({"version": version, "digest": digest, "tests": tests}),
        )?;
        let answers: Vec<_> = ask
            .iter()
            .zip(answers)
            .map(|(q, [without, with])| json!({"question": q, "without": without, "with": with}))
            .collect();
        Ok(
            json!({"done": true, "id": one["id"], "claimed": one["tests"], "tests": tests,
                  "answers": answers, "page": site.at.site}),
        )
    })();
    let _ = fs::remove_file(&file);
    result
}

// ---- commands

pub fn told(v: Value) -> Result<()> {
    let mut err = std::io::stderr();
    let line = if let Some(name) = v["base"].as_str() {
        format!("downloading the model {name}\n")
    } else if let Some(name) = v["trying"].as_str() {
        format!("trying {name}\n")
    } else if let Some(p) = v["percent"].as_u64().or(v["testing"].as_u64()) {
        format!("\r{p}%{}", if p >= 99 { "\n" } else { "" })
    } else {
        return Ok(());
    };
    if err.is_terminal() {
        let _ = write!(err, "{line}");
    }
    Ok(())
}

fn right(v: &Value) -> String {
    if v.is_null() {
        return "not tested".into();
    }
    format!(
        "{} of {} general questions right, {} before it was trained",
        v["after"], v["total"], v["before"]
    )
}

pub fn run(home: &Path, fetch: Fetch, command: Command, as_json: bool) -> Result<()> {
    let show = |v: &Value, text: &dyn Fn()| {
        if as_json {
            println!("{v}");
        } else {
            text();
        }
    };
    let line = |v: &Value, name: &str| clean(text(v, name)).replace('\n', "\n    ");
    match command {
        Command::Use { site } => {
            let site = choose(home, &site)?;
            show(&json!({ "site": site }), &|| {
                println!("using the market at {site}")
            });
        }
        Command::Connect { no_open } => {
            let link = start_link(home)?;
            eprintln!(
                "Open {}\nand allow it there if the code is {}",
                link.page, link.code
            );
            if !no_open {
                let _ = crate::app::open_page(home, &link.page);
            }
            let mut left = link.seconds;
            while !finish_link(home, &link)? {
                ensure!(left >= 2, "nobody allowed it in time");
                std::thread::sleep(Duration::from_secs(2));
                left -= 2;
            }
            show(&json!({"connected": true}), &|| println!("connected"));
        }
        Command::Disconnect => {
            let told = disconnect(home)?;
            show(&json!({"connected": false, "told": told}), &|| {
                println!("disconnected");
                if !told {
                    println!("The market did not answer. Remove this computer on its website too.");
                }
            });
        }
        Command::Search { words } => {
            let all = search(home, &words)?;
            show(&all, &|| {
                let all = all.as_array().map_or(&[][..], Vec::as_slice);
                if all.is_empty() {
                    println!("nothing found");
                }
                for w in all {
                    let offers = w["offers"].as_array().map_or(&[][..], Vec::as_slice);
                    let price = match offers.first().and_then(|o| o["price"].as_i64()) {
                        None => "not offered".into(),
                        Some(0) => "free".into(),
                        Some(p) => format!("${}", dollars(p)),
                    };
                    println!("{} ({price})\n    {}", line(w, "id"), line(w, "about"));
                    println!("    trained on {}", line(&w["base"], "name"));
                    println!("    its creator: {}", right(&w["tests"]));
                    println!("    a reviewer:  {}", right(&w["checked"]));
                }
            });
        }
        Command::Get { id, name } => {
            let r = get(home, fetch, &id, name.as_deref(), &told)?;
            show(&r, &|| {
                let w = text(&r, "worker");
                println!("{} is now your worker {w}", line(&r, "id"));
                println!("  langrad ask \"...\" --worker {w}");
            });
        }
        Command::Publish(a) => {
            let wanted = Wanted {
                worker: a.worker,
                name: a.name,
                about: a.about,
                terms: a.terms,
                price: price(&a.price)?,
                days: a.days,
                commercial: a.commercial,
            };
            let r = prepare(home, wanted, a.device, &told)?;
            eprintln!("{}", shown(&r)?);
            if !a.yes {
                ensure!(
                    std::io::stdin().is_terminal(),
                    "add --yes to hand it in without being asked"
                );
                eprint!("Hand it in now? [y/N] ");
                let mut said = String::new();
                std::io::stdin().lock().read_line(&mut said)?;
                ensure!(said.trim().eq_ignore_ascii_case("y"), "not handed in");
            }
            let code = policy::approval(policy::Action::Publish, &r.subject()?);
            let done = publish(home, &r, &code)?;
            show(&done, &|| {
                println!(
                    "handed in as version {}. A reviewer looks at it before others can get it.",
                    done["version"]
                );
            });
        }
        Command::Holder => {
            let v = holder(home)?;
            show(&v, &|| {
                if text(&v, "token").is_empty() {
                    println!("this market names no token, so there are no levels here");
                    return;
                }
                let s = &v["standing"];
                let name = |l: &Value| match l["name"].as_str() {
                    Some(n) => clean(n),
                    None => "none".into(),
                };
                println!("you hold     {} tokens", tokens(&s["holds"]));
                println!("level today  {}", name(&s["today"]));
                println!(
                    "from 00:00 UTC, if you move nothing: {}",
                    name(&s["tomorrow"])
                );
                for l in v["levels"].as_array().into_iter().flatten() {
                    let from = format!("  {} from {} tokens", name(l), tokens(&l["from"]));
                    match l["daily_units"].as_i64() {
                        Some(units) if units > 0 => println!("{from}: {units} service units a day"),
                        _ => println!("{from}"),
                    }
                }
                if s["today"]["daily_units"].as_i64() > Some(0) {
                    println!("claim the units of a day on the website of the market");
                }
            });
        }
        Command::Mine => {
            let me = me(home)?;
            show(&me, &|| {
                let list = |name: &str| me[name].as_array().cloned().unwrap_or_default();
                for w in list("work") {
                    println!(
                        "{}\t{}\t{}",
                        line(&w, "id"),
                        line(&w, "state"),
                        line(&w, "note")
                    );
                }
                println!("earned  {}", earned(&me["earned"]));
                for l in list("licences") {
                    println!("licence {}\t{}", line(&l, "worker"), line(&l, "state"));
                }
            });
        }
        Command::Check {
            version,
            ask,
            device,
        } => {
            let r = check(home, fetch, version, &ask, device, &told)?;
            show(&r, &|| {
                println!("{}", line(&r, "id"));
                println!("  its creator: {}", right(&r["claimed"]));
                println!("  measured:    {}", right(&r["tests"]));
                for a in r["answers"].as_array().into_iter().flatten() {
                    println!("\n> {}", line(a, "question"));
                    println!(
                        "without: {}\nwith:    {}",
                        line(a, "without"),
                        line(a, "with")
                    );
                }
                println!("\nAllow or refuse it at {}", text(&r, "page"));
            });
        }
    }
    Ok(())
}

fn earned(v: &Value) -> String {
    let part = |k: &str| dollars(v[k].as_i64().unwrap_or(0));
    format!(
        "${} waiting, ${} ready, ${} on the way, ${} paid out",
        part("waiting"),
        part("ready"),
        part("on_the_way"),
        part("paid")
    )
}

/// Everything about a hand-in, for a person to read before the yes
fn shown(r: &Ready) -> Result<String> {
    let w = &r.wanted;
    let mut out = format!(
        "{} version {} goes to {} as {}\n",
        w.worker, r.number, r.site, w.name
    );
    if !r.note.is_empty() {
        out += &format!("After the training: {}\n", clean(&r.note));
    }
    let t = &r.tests;
    out += &format!(
        "General questions: {} of {} right, {} before it was trained\n",
        t.after, t.total, t.before
    );
    out += &format!(
        "Trained on {}, licence {}. You must be allowed to sell work based on it.\n",
        r.base.name, r.base.license
    );
    let price = if w.price == 0 {
        "free".to_string()
    } else {
        format!("${}", dollars(w.price))
    };
    let days = w
        .days
        .map_or("for ever".into(), |d| format!("for {d} days"));
    out += &format!("Price: {price}, {days}\n\n");
    out += "Everybody who gets it can bring out what it learned:\n";
    for l in &r.lessons {
        let mark = if l.look { "LOOK CLOSELY  " } else { "" };
        out += &format!("  {mark}{} -> {}\n", clean(&l.question), clean(&l.answer));
    }
    if r.forgotten > 0 {
        out += &format!(
            "  and {} corrections that you have forgotten since. It still knows them; teach it again to be sure.\n",
            r.forgotten
        );
    }
    if r.unknown {
        out += "  Langrad does not know everything this version learned from. You must know it.\n";
    }
    out += "A correction you changed after the training is shown as it is now, not as it was learned.\n";
    Ok(out)
}

#[cfg(test)]
mod tests;

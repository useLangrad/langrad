//! Commands for sharing a worker through a link, and for talking to one.

use crate::{
    adult::{self, Kind},
    chatting::clean,
    corrections::private_file,
    open_chat, workers,
};
use anyhow::{Context, Result, ensure};
use clap::Args;
use engine::{Device, store::Store};
use serde::{Deserialize, Serialize};
use serde_json::json;
use share::{
    Card, Event, Key, PAGE, RELAYS,
    away::DESK,
    check_relay,
    host::{self, Desk, News, Open, Shared},
    link,
    model::ModelAnswerer,
    net::new_key,
    visit::{self, Visit},
};
use std::{
    fs,
    io::{BufRead, IsTerminal, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Args)]
pub struct ShareArgs {
    worker: String,
    /// The name visitors see
    #[arg(long)]
    name: Option<String>,
    /// How you call yourself
    #[arg(long, default_value = "")]
    by: String,
    /// Its first words
    #[arg(long, default_value = "Hello! Ask me something.")]
    hello: String,
    /// Standing instructions for its answers. A visitor may get them out of it.
    #[arg(long, default_value = "")]
    about: String,
    /// Also show it in the public list, for everybody
    #[arg(long)]
    public: bool,
    /// Answers in an hour, for all visitors together
    #[arg(long, default_value_t = 60)]
    most: usize,
    /// Make a new link; the old one never works again
    #[arg(long)]
    new_link: bool,
    /// Relays to use instead of the usual ones, such as wss://relay.example.org
    #[arg(long)]
    relay: Vec<String>,
    /// Take questions also while this computer is off: visitors can leave
    /// one, sealed, on a server of Langrad for a day at most, and the worker
    /// answers when it is shared again. Without this, the worker is taken
    /// off that server.
    #[arg(long)]
    away: bool,
    /// Do not ask before sharing
    #[arg(long)]
    yes: bool,
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    device: Device,
}

/// The away desk over the internet (apps/answers). It gets only signed and
/// sealed events.
pub struct HttpDesk {
    agent: ureq::Agent,
    at: String,
}

impl HttpDesk {
    /// LANGRAD_AWAY names another desk, for trying it on this computer.
    pub fn open() -> Result<Self> {
        let at = std::env::var("LANGRAD_AWAY").unwrap_or_else(|_| DESK.to_string());
        ensure!(
            at == DESK || at.starts_with("http://127.0.0.1:"),
            "the away desk is {DESK}, or one on this computer"
        );
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent("langrad")
            .build()
            .into();
        Ok(Self { agent, at })
    }

    fn read(mut answer: ureq::http::Response<ureq::Body>) -> Result<serde_json::Value> {
        let status = answer.status().as_u16();
        let text = answer
            .body_mut()
            .with_config()
            .limit(8 << 20)
            .read_to_string()?;
        let v: serde_json::Value = serde_json::from_str(&text)
            .with_context(|| format!("the away desk gave no usable answer ({status})"))?;
        ensure!(
            status == 200,
            "the away desk says: {}",
            clean(v["why"].as_str().unwrap_or("no reason"))
        );
        Ok(v)
    }
}

impl Desk for HttpDesk {
    fn put(&self, e: &Event) -> Result<()> {
        let sent = self
            .agent
            .post(format!("{}/put", self.at))
            .header("Content-Type", "application/json")
            .send(serde_json::to_string(e)?)
            .map_err(|_| anyhow::anyhow!("the away desk cannot be reached"))?;
        Self::read(sent).map(|_| ())
    }

    fn waiting(&self, key: &str) -> Result<Vec<Event>> {
        let got = self
            .agent
            .get(format!("{}/box?key={key}", self.at))
            .call()
            .map_err(|_| anyhow::anyhow!("the away desk cannot be reached"))?;
        Ok(serde_json::from_value(Self::read(got)?["left"].take())?)
    }
}

/// Whether the worker stands at the away desk, as far as this computer knows
fn at_desk(home: &Path, worker: &str) -> std::path::PathBuf {
    home.join("workers").join(worker).join("away")
}

/// The key of a worker and, if it takes questions while this computer is
/// off, the away desk. A link that ends, or a worker that no longer takes
/// such questions, leaves the desk with all that waits for it there.
pub fn key_and_desk(
    home: &Path,
    worker: &str,
    new_link: bool,
    away: bool,
) -> Result<(Key, Option<Arc<dyn Desk>>)> {
    let marker = at_desk(home, worker);
    if marker.exists() && (new_link || !away) {
        let old = key(home, worker, false)?;
        host::leave_desk(&HttpDesk::open()?, &old)
            .context("the worker could not be taken off the away desk; try again")?;
        fs::remove_file(&marker)?;
    }
    let key = key(home, worker, new_link)?;
    if !away {
        return Ok((key, None));
    }
    fs::write(&marker, "")?;
    Ok((key, Some(Arc::new(HttpDesk::open()?))))
}

/// Everything a person says yes to when sharing
#[derive(Serialize, Deserialize, Clone)]
pub struct Wanted {
    pub worker: String,
    /// The name visitors see
    pub name: String,
    pub by: String,
    pub hello: String,
    pub about: String,
    pub public: bool,
    /// Answers in an hour, for all visitors together
    pub most: usize,
    pub new_link: bool,
    /// Take questions while this computer is off
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub away: bool,
}

impl Wanted {
    /// What the yes is bound to
    pub fn subject(&self) -> Result<String> {
        Ok(format!("share {}", serde_json::to_string(self)?))
    }
}

/// What visitors will see, and whether the worker learned from corrections
pub fn prepare(home: &Path, w: &Wanted) -> Result<(Card, bool)> {
    let active = workers::active(home, &w.worker)?;
    // Nobody asks visitors for their age.
    ensure!(
        adult::kind(&active.model) == Kind::Usual,
        "a worker with an uncensored model or one for adults cannot be shared"
    );
    let name = if w.name.trim().is_empty() {
        &w.worker
    } else {
        &w.name
    };
    let card = Card {
        name: name.clone(),
        by: w.by.clone(),
        hello: w.hello.clone(),
        model: active.model.clone(),
        terms: String::new(),
    }
    .cleaned();
    ensure!(
        !w.public || card.fit_for_list(),
        "the public list takes no links, and no name that contains Langrad"
    );
    ensure!(
        (1..=1000).contains(&w.most),
        "the answers in an hour are between 1 and 1000"
    );
    Ok((card, active.adapter.is_some()))
}

/// The key behind the link of a worker, so that the link stays the same.
pub fn key(home: &Path, worker: &str, new: bool) -> Result<Key> {
    let folder = home.join("workers").join(worker);
    fs::create_dir_all(&folder)?;
    let file = folder.join("share.key");
    if !new && file.exists() {
        return Key::from_hex(&fs::read_to_string(&file)?);
    }
    let key = new_key()?;
    private_file(&file, true)?.write_all(key.secret().as_bytes())?;
    Ok(key)
}

pub fn share(home: &Path, store: &Store, a: &ShareArgs, as_json: bool) -> Result<()> {
    let active = workers::active(home, &a.worker)?;
    for r in &a.relay {
        check_relay(r)?;
    }
    ensure!(a.relay.len() <= 5, "name five relays at most");
    let relays = if a.relay.is_empty() {
        RELAYS.map(String::from).to_vec()
    } else {
        a.relay.clone()
    };
    let wanted = Wanted {
        worker: a.worker.clone(),
        name: a.name.clone().unwrap_or_default(),
        by: a.by.clone(),
        hello: a.hello.clone(),
        about: a.about.clone(),
        public: a.public,
        most: a.most,
        new_link: a.new_link,
        away: a.away,
    };
    let (card, learned) = prepare(home, &wanted)?;
    if !a.yes {
        eprintln!("Everybody with the link can ask {}.", a.worker);
        if learned {
            eprintln!(
                "It learned from your corrections and can repeat what is in them.\n\
                 Do not share it if they hold anything private."
            );
        }
        if a.away {
            eprintln!(
                "While this computer is off, visitors can leave a question. It waits sealed on a\n\
                 server of Langrad, which cannot read it, for a day at most. The name and first\n\
                 words of the worker stay there for 30 days, for everybody with the link."
            );
        }
        ensure!(
            std::io::stdin().is_terminal(),
            "add --yes to share without being asked"
        );
        eprint!("Share it now? [y/N] ");
        let mut said = String::new();
        std::io::stdin().lock().read_line(&mut said)?;
        ensure!(said.trim().eq_ignore_ascii_case("y"), "not shared");
    }
    let subject = wanted.subject()?;
    let code = policy::approval(policy::Action::Publish, &subject);
    let shared = policy::Gate::open(home, &format!("share {}", a.worker))?.act_approved(
        policy::Action::Publish,
        if a.public {
            "through a link and in the public list"
        } else {
            "through a link"
        },
        &subject,
        &code,
        || {
            let (key, desk) = key_and_desk(home, &a.worker, a.new_link, a.away)?;
            Ok(Shared {
                key,
                card,
                relays,
                listed: a.public,
                desk,
            })
        },
    )?;
    let answerer = ModelAnswerer {
        chat: open_chat(
            store,
            &active.model,
            a.device,
            4096,
            active.adapter.as_deref(),
        )?,
        about: a.about.clone(),
        max_tokens: 512,
    };
    let link = link(PAGE, &shared.key.public(), &shared.relays);
    if as_json {
        println!("{}", json!({"link": link, "public": a.public}));
    } else {
        println!("{link}\n");
        println!("It answers while this runs. Press Enter to end it.");
    }
    let stop = Arc::new(AtomicBool::new(false));
    let end = stop.clone();
    std::thread::spawn(move || {
        let mut line = String::new();
        // Without a keyboard it runs until it is stopped from outside.
        if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) > 0 {
            end.store(true, Ordering::Relaxed);
        }
    });
    host::run(&shared, answerer, Open::new(a.most), &stop, |n| {
        if !as_json {
            eprintln!("{}", told(&n));
        }
    })?;
    if !as_json {
        println!("no longer shared");
    }
    Ok(())
}

pub fn told(n: &News) -> String {
    let short = |v: &str| v.chars().take(8).collect::<String>();
    match n {
        News::Connected(0) => "no relay can be reached; trying again".into(),
        News::Connected(n) => format!("connected to {n} relays"),
        News::Answered { visitor } => format!("answered visitor {}", short(visitor)),
        News::Left(1) => "1 question was left while this computer was off".into(),
        News::Left(n) => format!("{n} questions were left while this computer was off"),
        News::Refused { visitor, why } => format!("visitor {}: {why}", short(visitor)),
        News::Failed(why) => format!("an answer failed: {why}"),
    }
}

pub fn talk(link: &str, as_json: bool) -> Result<()> {
    ensure!(!as_json, "talk has no JSON output");
    let mut visit = Visit::open(link)?;
    let card = visit.card()?;
    let by = if card.by.is_empty() {
        String::new()
    } else {
        format!(", shared by {}", clean(&card.by))
    };
    println!("{}{by} ({})", clean(&card.name), clean(&card.model));
    if !card.terms.is_empty() {
        println!("{}", clean(&card.terms));
    }
    println!("The person who shares it can read what you write.\n");
    println!("{}\n", clean(&card.hello));
    let mut lines = std::io::stdin().lock().lines();
    loop {
        print!("> ");
        std::io::stdout().flush()?;
        let Some(line) = lines.next() else {
            return Ok(());
        };
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let said = visit.ask(&line, |p| {
            print!("{}", clean(p));
            let _ = std::io::stdout().flush();
        });
        match said {
            Ok(_) => println!("\n"),
            Err(e) => println!("{e:#}\n"),
        }
    }
}

pub fn network(as_json: bool) -> Result<()> {
    let relays = RELAYS.map(String::from);
    let all = visit::list(&relays, Duration::from_secs(4)).context("looking at the public list")?;
    if as_json {
        let all: Vec<_> = all
            .iter()
            .map(|(k, c)| json!({"link": link(PAGE, k, &relays), "card": c}))
            .collect();
        println!("{}", serde_json::to_string(&all)?);
        return Ok(());
    }
    if all.is_empty() {
        println!("nobody shares a worker with everybody right now");
    }
    for (k, c) in all {
        println!(
            "{} ({}) {}",
            clean(&c.name),
            clean(&c.model),
            clean(&c.terms)
        );
        if !c.by.is_empty() {
            println!("    by {}", clean(&c.by));
        }
        println!("    {}\n    {}", clean(&c.hello), link(PAGE, &k, &relays));
    }
    Ok(())
}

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
    Card, Key, PAGE, RELAYS, check_relay,
    host::{self, News, Open, Shared},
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
    /// Do not ask before sharing
    #[arg(long)]
    yes: bool,
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    device: Device,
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
            Ok(Shared {
                key: key(home, &a.worker, a.new_link)?,
                card,
                relays,
                listed: a.public,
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

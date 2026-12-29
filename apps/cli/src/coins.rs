//! Commands for looking at tokens and for launching a coin.

use crate::{chatting::clean, corrections::private_file, open_chat};
use anyhow::{Context, Result, ensure};
use chain::{
    Watch,
    node::{Network, Service},
};
use clap::{Args, Subcommand};
use engine::{Device, SamplerConfig, store::Store};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, IsTerminal, Read, Write},
    ops::ControlFlow,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use tokens::{
    Report, Rules,
    launch::{self, Decided, Desk, KEYS, Launched, Plan, Pons},
    look, new_launches,
};

/// The chain makes about nine blocks a second.
pub const BLOCKS_IN_AN_HOUR: u64 = 31_000;

#[derive(Subcommand)]
pub enum Token {
    /// Say who holds a token on Robinhood Chain, who launched it, and what
    /// does not fit your rules. No advice, and no promise that it is safe.
    Check {
        address: String,
        /// Look at it as it was at this block
        #[arg(long)]
        block: Option<u64>,
    },
    /// Show tokens launched a short time ago
    New {
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u64).range(1..=48))]
        hours: u64,
    },
    /// Show your rules, or change them: largest=8 holders=50
    Rules { changes: Vec<String> },
    /// Save the key of your Pons account, read from the keyboard or a pipe
    Key {
        /// Erase the saved key
        #[arg(long)]
        forget: bool,
    },
    /// Launch a coin on Robinhood Chain through Pons, after asking you
    Launch(LaunchArgs),
}

#[derive(Args)]
pub struct LaunchArgs {
    #[arg(long, required_unless_present = "idea")]
    name: Option<String>,
    /// Up to 10 capital letters and digits
    #[arg(long, required_unless_present = "idea")]
    symbol: Option<String>,
    /// Let a model on this computer find the name and ticker you left out
    #[arg(long)]
    idea: Option<String>,
    #[arg(long, default_value = "qwen3-1.7b")]
    model: String,
    /// PNG, JPEG or WebP, up to 5 MB. `langrad draw` can make one.
    #[arg(long)]
    image: PathBuf,
    /// Percent of each trade that goes to you, 0 to 10, on top of the usual fee
    #[arg(long, default_value_t = 0.0)]
    creator_tax: f64,
    #[arg(long)]
    website: Option<String>,
    #[arg(long)]
    twitter: Option<String>,
    #[arg(long)]
    telegram: Option<String>,
    /// Only let Pons check it; launch nothing
    #[arg(long)]
    rehearse: bool,
}

fn key_file(home: &Path) -> PathBuf {
    home.join("pons.key")
}

pub fn has_key(home: &Path) -> bool {
    key_file(home).exists()
}

pub fn save_key(home: &Path, key: &str) -> Result<()> {
    Pons::new(key)?;
    Ok(private_file(&key_file(home), true)?.write_all(key.trim().as_bytes())?)
}

pub fn forget_key(home: &Path) -> Result<()> {
    if has_key(home) {
        fs::remove_file(key_file(home))?;
    }
    Ok(())
}

/// The connection to Pons with the saved key
pub fn desk(home: &Path) -> Result<Pons> {
    let key = fs::read_to_string(key_file(home)).ok().with_context(|| {
        format!("make a key at {KEYS} and save it first with `langrad token key`")
    })?;
    Pons::new(&key)
}

/// What a yes to a launch is bound to: every detail, and the picture
pub fn subject(plan: &Plan) -> Result<String> {
    let picture: String = Sha256::digest(&plan.image)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(format!("launch {} {picture}", serde_json::to_string(plan)?))
}

/// Launch for real, if `code` approves exactly this plan.
pub fn launch(
    home: &Path,
    desk: &dyn Desk,
    plan: &Plan,
    code: &str,
    say: impl FnMut(&str),
) -> Result<Launched> {
    let gate = policy::Gate::open(home, "launch a coin")?;
    let detail = format!("{} ({}) on Robinhood Chain", plan.name, plan.symbol);
    gate.act_approved(
        policy::Action::Publish,
        &detail,
        &subject(plan)?,
        code,
        || send(home, desk, plan, say),
    )
}

fn send(home: &Path, desk: &dyn Desk, plan: &Plan, say: impl FnMut(&str)) -> Result<Launched> {
    // Kept until the launch is decided, so that running this again after a
    // break asks about the same launch and does not make a second coin.
    let file = home.join("launch.try");
    let number = match fs::read_to_string(&file) {
        Ok(n) => n,
        Err(_) => {
            let mut raw = [0u8; 16];
            getrandom::fill(&mut raw).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
            let n: String = raw.iter().map(|b| format!("{b:02x}")).collect();
            private_file(&file, true)?.write_all(n.as_bytes())?;
            n
        }
    };
    let done = launch::launch(desk, plan, &number, Duration::from_secs(180), say);
    if done.as_ref().map_or_else(|e| e.is::<Decided>(), |_| true) {
        fs::remove_file(&file)?;
    }
    done
}

pub fn run(home: &Path, store: &Store, command: Token, as_json: bool) -> Result<()> {
    let node = || Service::new(&Watch::open(home)?.service(Network::Main)?);
    match command {
        Token::Check { address, block } => {
            let r = look(&node()?, &address, block)?;
            let checks = Rules::load(home)?.check(&r);
            if as_json {
                println!("{}", json!({"report": r, "checks": checks}));
            } else {
                print!("{}", told(&r, &checks));
            }
        }
        Token::New { hours } => {
            let all = new_launches(&node()?, hours * BLOCKS_IN_AN_HOUR)?;
            if as_json {
                let all: Vec<_> = all
                    .iter()
                    .map(|(t, b)| json!({"token": t, "block": b}))
                    .collect();
                println!("{}", serde_json::to_string(&all)?);
            } else {
                for (token, block) in all.iter().take(50) {
                    println!("{token}  block {block}");
                }
                println!(
                    "{} launches. Look at one: langrad token check 0x…",
                    all.len()
                );
            }
        }
        Token::Rules { changes } => {
            let mut rules = Rules::load(home)?;
            changes.iter().try_for_each(|c| rules.set(c))?;
            if !changes.is_empty() {
                rules.save(home)?;
            }
            println!("{}", serde_json::to_string_pretty(&rules)?);
        }
        Token::Key { forget } => {
            if forget {
                forget_key(home)?;
                eprintln!("erased here. Also end the key at {KEYS}");
                return Ok(());
            }
            eprintln!("make a key at {KEYS} and paste it here:");
            let mut key = String::new();
            std::io::stdin().lock().take(1000).read_line(&mut key)?;
            save_key(home, &key)?;
            eprintln!("saved in your private folder on this computer");
        }
        Token::Launch(a) => start(home, store, &a, as_json)?,
    }
    Ok(())
}

pub fn told(r: &Report, checks: &[tokens::Check]) -> String {
    let mut out = format!(
        "{}  {}\nblock {}, {} tokens, {} transfers added up\n\n",
        clean(&r.symbol),
        r.token,
        r.block,
        r.supply,
        r.transfers
    );
    for c in checks {
        let mark = if c.broken { "!" } else { " " };
        out += &format!("{mark} {}: {} (your rule: {})\n", c.what, c.found, c.limit);
    }
    out += &format!("\nin the pool or not sold yet: {:.1}%\n", r.pool);
    if let Some(c) = &r.creator {
        out += &format!(
            "creator {}: holds {:.1}%, sent away {:.1}% so far\n",
            c.address, c.holds, c.sent
        );
    }
    out += "largest holders:\n";
    for h in r.top.iter().take(10) {
        out += &format!("  {:>5.1}%  {}  {}\n", h.share, h.address, h.kind);
    }
    for u in &r.unknown {
        out += &format!("not known: {u}\n");
    }
    let broken = checks.iter().filter(|c| c.broken).count();
    out += &match broken {
        0 => "\nIt breaks none of your rules. That does not make it safe.\n".to_string(),
        n => format!("\nIt breaks {n} of your rules.\n"),
    };
    out
}

/// The name and ticker in the model's answer, made to fit
fn proposal(answer: &str) -> Option<(String, String)> {
    let after = |label: &str| {
        let line = answer
            .lines()
            .find(|l| l.trim().to_lowercase().starts_with(label))?;
        Some(line.trim()[label.len()..].to_string())
    };
    let words: String = after("name:")?
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    let mut name = String::new();
    for w in words.split_whitespace() {
        if name.len() + w.len() + 1 > 32 {
            break;
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name += w;
    }
    let symbol: String = after("ticker:")?
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(10)
        .collect::<String>()
        .to_uppercase();
    (!name.is_empty() && !symbol.is_empty()).then_some((name, symbol))
}

fn invent(store: &Store, a: &LaunchArgs, idea: &str) -> Result<(String, String)> {
    let mut chat = open_chat(store, &a.model, Device::Auto, 2048, None)?;
    let question = format!(
        "Invent a short, catchy name and a ticker of 3 to 6 letters for a coin about: {idea}\n\
         Do not use the name of a real company, person or existing coin.\n\
         Answer with exactly two lines:\nName: ...\nTicker: ..."
    );
    let seed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_secs();
    for seed in seed..seed + 3 {
        let sampling = SamplerConfig {
            temperature: 0.8,
            top_p: 0.9,
            top_k: 40,
            seed,
        };
        let answer = chat.ask(&question, 400, sampling, |_| ControlFlow::Continue(()))?;
        if let Some(found) = proposal(&answer.text) {
            return Ok(found);
        }
    }
    anyhow::bail!("the model found no usable name; give --name and --symbol yourself")
}

fn start(home: &Path, store: &Store, a: &LaunchArgs, as_json: bool) -> Result<()> {
    let desk = desk(home)?;
    let (name, symbol) = match (&a.name, &a.symbol, &a.idea) {
        (Some(n), Some(s), _) => (n.clone(), s.clone()),
        (n, s, Some(idea)) => {
            let (name, symbol) = invent(store, a, idea)?;
            (n.clone().unwrap_or(name), s.clone().unwrap_or(symbol))
        }
        _ => anyhow::bail!("give --name and --symbol, or --idea"),
    };
    let plan = Plan {
        name,
        symbol,
        image: fs::read(&a.image).with_context(|| a.image.display().to_string())?,
        creator_tax: a.creator_tax,
        website: a.website.clone(),
        twitter: a.twitter.clone(),
        telegram: a.telegram.clone(),
    };
    let found = launch::rehearse(&desk, &plan)?;
    if a.rehearse {
        if as_json {
            println!("{}", json!({"plan": plan, "rehearsal": found}));
        } else {
            println!(
                "{} ({}) can be launched. Nothing was launched.",
                plan.name, plan.symbol
            );
        }
        return Ok(());
    }
    eprintln!("Name            {}", plan.name);
    eprintln!("Ticker          {}", plan.symbol);
    eprintln!("Picture         {}", a.image.display());
    eprintln!("Your part       {}% of each trade", plan.creator_tax);
    for (what, link) in [
        ("Website", &plan.website),
        ("Twitter", &plan.twitter),
        ("Telegram", &plan.telegram),
    ] {
        if let Some(link) = link {
            eprintln!("{what:<16}{link}");
        }
    }
    eprintln!(
        "\nThis makes a real coin on Robinhood Chain, for everybody and for ever. It cannot\n\
         be taken back or changed. Pons sends it, under its own terms, and your part of\n\
         the trades goes to the wallet of your Pons account. The rules where you live may\n\
         not allow it; that is for you to find out."
    );
    ensure!(
        std::io::stdin().is_terminal(),
        "a launch needs a person at the keyboard"
    );
    eprint!("\nType the ticker {} to launch it: ", plan.symbol);
    let mut said = String::new();
    std::io::stdin().lock().read_line(&mut said)?;
    ensure!(said.trim() == plan.symbol, "nothing was launched");

    let code = policy::approval(policy::Action::Publish, &subject(&plan)?);
    let done = launch(home, &desk, &plan, &code, |s| eprintln!("{s}"))?;
    if as_json {
        println!("{}", serde_json::to_string(&done)?);
    } else {
        println!("launched {}: {}", plan.symbol, done.token);
        println!("{}/token/{}", Network::Main.explorer(), done.token);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::cell::Cell;

    struct Pretended(Cell<usize>);

    impl Desk for Pretended {
        fn ask(&self, _: &str, body: Option<&Value>, _: Option<&str>) -> Result<(u16, Value)> {
            self.0.set(self.0.get() + 1);
            let token = format!("0x{}", "1".repeat(40));
            Ok(match body {
                Some(_) => (202, json!({"id": "l1", "poll_after_ms": 1})),
                None => (
                    200,
                    json!({"status": "confirmed", "token": token, "tx_hash": "0x2"}),
                ),
            })
        }
    }

    #[test]
    fn a_launch_needs_a_yes_to_exactly_this_coin() {
        let home = std::env::temp_dir().join(format!("langrad-coin-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        let desk = Pretended(Cell::new(0));
        let plan = Plan {
            name: "Night Cat".into(),
            symbol: "NCAT".into(),
            image: b"\x89PNG 1".to_vec(),
            ..Plan::default()
        };
        let yes = |p: &Plan| policy::approval(policy::Action::Publish, &subject(p).unwrap());
        let mut other_picture = plan.clone();
        other_picture.image = b"\x89PNG 2".to_vec();
        let mut other_part = plan.clone();
        other_part.creator_tax = 9.0;
        for code in [String::new(), yes(&other_picture), yes(&other_part)] {
            let e = launch(&home, &desk, &plan, &code, |_| ()).unwrap_err();
            assert!(e.to_string().contains("not approved"), "{e}");
        }
        assert_eq!(desk.0.get(), 0, "Pons was asked without a yes");
        launch(&home, &desk, &plan, &yes(&plan), |_| ()).unwrap();
        assert!(!home.join("launch.try").exists());
        let seen = policy::activity(&home, 9).unwrap();
        let results: Vec<_> = seen.iter().map(|e| e.result.as_str()).collect();
        assert_eq!(results, ["refused", "refused", "refused", "done"]);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_proposal_is_made_to_fit() {
        let said = "Sure!\n Name: Night-Owl's Club!\nTicker: $nowl";
        let expected = ("Night Owl s Club".to_string(), "NOWL".to_string());
        assert_eq!(proposal(said), Some(expected));
        let long = format!("name: {}\nticker: abcdefghijklmn", "word ".repeat(20));
        let (name, symbol) = proposal(&long).unwrap();
        assert!(name.len() <= 32 && !name.ends_with(' '));
        assert_eq!(symbol, "ABCDEFGHIJ");
        assert_eq!(proposal("Name: \nTicker: X"), None);
        assert_eq!(proposal("no idea"), None);
    }
}

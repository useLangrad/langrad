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
use std::{
    fs,
    io::{BufRead, IsTerminal, Read, Write},
    ops::ControlFlow,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use tokens::{
    Report, Rules,
    launch::{self, Decided, KEYS, Plan, Pons},
    look, new_launches,
};

/// The chain makes about nine blocks a second.
const BLOCKS_IN_AN_HOUR: u64 = 31_000;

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
            let file = key_file(home);
            if forget {
                if file.exists() {
                    fs::remove_file(&file)?;
                }
                eprintln!("erased here. Also end the key at {KEYS}");
                return Ok(());
            }
            eprintln!("make a key at {KEYS} and paste it here:");
            let mut key = String::new();
            std::io::stdin().lock().take(1000).read_line(&mut key)?;
            Pons::new(&key)?;
            private_file(&file, true)?.write_all(key.trim().as_bytes())?;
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
    let key = fs::read_to_string(key_file(home)).ok().with_context(|| {
        format!("make a key at {KEYS} and save it first with `langrad token key`")
    })?;
    let desk = Pons::new(&key)?;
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
    let done = launch::launch(&desk, &plan, &number, Duration::from_secs(180), |s| {
        eprintln!("{s}")
    });
    if done.as_ref().map_or_else(|e| e.is::<Decided>(), |_| true) {
        fs::remove_file(&file)?;
    }
    let done = done?;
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

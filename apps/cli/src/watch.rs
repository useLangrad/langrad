//! Commands and notifications for watching public addresses.

use anyhow::{Context, Result, ensure};
use chain::{
    Checked, Event, Watch,
    node::{Network, Service},
};
use clap::Subcommand;
use serde_json::json;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Subcommand)]
pub enum Watching {
    /// Watch a public address on Robinhood Chain
    Add {
        address: String,
        /// What you call it
        #[arg(long)]
        name: String,
        /// Tell when its ETH changes by this much
        #[arg(long, default_value = "0.1")]
        eth: String,
        /// The address is on the test network
        #[arg(long)]
        test_network: bool,
    },
    /// Show what is watched
    List,
    /// Stop watching, and erase what was found
    Remove { id: i64 },
    /// Tell about one token only from this amount on
    Limit {
        id: i64,
        /// Address of the token's contract
        token: String,
        amount: String,
    },
    /// Look once
    Check,
    /// Look again and again, and tell what is new, until Ctrl-C
    Run {
        /// Seconds between two looks
        #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u64).range(15..))]
        every: u64,
    },
    /// What was found, newest first
    Events {
        /// Also what was not worth telling
        #[arg(long)]
        all: bool,
    },
    /// Use your own chain service. Its address is read from the keyboard or a
    /// pipe, because it can hold a key.
    Service {
        #[arg(long)]
        test_network: bool,
        /// Use the public service of the chain again
        #[arg(long)]
        public: bool,
    },
}

fn network(test: bool) -> Network {
    if test { Network::Test } else { Network::Main }
}

/// One sentence for a notification or the terminal
pub fn sentence(e: &Event) -> String {
    let coin = if e.symbol.is_empty() {
        format!("of token {}", e.token)
    } else {
        e.symbol.clone()
    };
    let amount = match &*e.amount {
        "item" => format!("one item {coin}"),
        a => format!("{a} {coin}"),
    };
    let words = match &*e.kind {
        "received" => format!("{} received {amount} from {}", e.name, e.other),
        "sent" => format!("{} sent {amount} to {}", e.name, e.other),
        "may spend" | "may spend all" => match &*e.amount {
            "0" => format!("{} may no longer spend {coin} of {}", e.other, e.name),
            "all" => format!("{} may now spend ALL {coin} of {}", e.other, e.name),
            _ => format!("{} may now spend {amount} of {}", e.other, e.name),
        },
        "balance" => format!("the ETH of {} changed by {} ETH", e.name, e.amount),
        "outgoing" => format!("{} sent {} transactions", e.name, e.amount),
        "code" if e.risk == "wallet has code" => {
            format!("{} was a plain wallet and now has program code", e.name)
        }
        "code" => format!("the code of {} was changed", e.name),
        what if e.other.is_empty() => format!("contract {}: {what}", e.name),
        what => format!("contract {}: {what} {}", e.name, e.other),
    };
    if e.state == "reversed" {
        format!("taken back, this did not happen after all: {words}")
    } else {
        words
    }
}

/// Look at every chain that has something to watch. Only one program at a
/// time, so that two never tell the same thing.
pub fn check(home: &Path) -> Result<Vec<Checked>> {
    let one = File::create(home.join("watch.lock"))?;
    one.lock()?;
    let mut watch = Watch::open(home)?;
    let mut out = Vec::new();
    for n in watch.networks()? {
        let node = Service::new(&watch.service(n)?)?;
        out.push(
            watch
                .check(n, &node)
                .with_context(|| n.name().to_string())?,
        );
    }
    Ok(out)
}

/// The text goes in through a pipe, because every user of this computer can
/// see the arguments of programs. Names are chosen by people, so quotes in
/// them must not become part of the script.
fn script(text: &str) -> String {
    let safe: String = text
        .chars()
        .filter(|c| !c.is_control())
        .flat_map(|c| match c {
            '"' | '\\' => vec!['\\', c],
            c => vec![c],
        })
        .collect();
    format!("display notification \"{safe}\" with title \"Langrad\"\n")
}

pub fn notify(events: &[Event]) {
    if events.is_empty() {
        return;
    }
    let text = match events {
        [one] => sentence(one),
        all => format!("{} new events. {}", all.len(), sentence(&all[0])),
    };
    tell(&text);
}

/// A notice of the system, outside of the window
pub fn tell(text: &str) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let child = Command::new("/usr/bin/osascript")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(mut c) = child {
        if let Some(mut to) = c.stdin.take() {
            let _ = to.write_all(script(text).as_bytes());
        }
        let _ = c.wait();
    }
}

fn show(events: &[Event], as_json: bool) -> Result<()> {
    for e in events {
        if as_json {
            println!("{}", serde_json::to_string(e)?);
            continue;
        }
        let sure = if e.state == "new" {
            " (not final yet)"
        } else {
            ""
        };
        println!("{}{sure}", sentence(e));
        if !e.token.is_empty() {
            println!("    contract {}", e.token);
        }
        if !e.transaction.is_empty() {
            let site = Network::from_number(e.network)?.explorer();
            println!("    {site}/tx/{}", e.transaction);
        }
    }
    Ok(())
}

pub fn run(home: &Path, c: Watching, as_json: bool) -> Result<()> {
    let watch = Watch::open(home)?;
    match c {
        Watching::Add {
            address,
            name,
            eth,
            test_network,
        } => {
            let n = network(test_network);
            let id = watch.add(n, &address, &name, &eth)?;
            if as_json {
                println!("{}", json!({"id": id, "network": n.number()}));
            } else {
                println!(
                    "watching {name} on {} as number {id}, from the first check on.\n\
                     The chain service you use will see this address.",
                    n.name()
                );
            }
        }
        Watching::List => {
            let all = watch.list()?;
            if as_json {
                println!("{}", serde_json::to_string(&all)?);
            } else if all.is_empty() {
                println!("nothing is watched");
            }
            for w in all.iter().filter(|_| !as_json) {
                println!(
                    "{}\t{}\t{}\t{} ETH\t{}",
                    w.id,
                    w.name,
                    w.address,
                    w.balance.as_deref().unwrap_or("?"),
                    Network::from_number(w.network)?.name()
                );
            }
        }
        Watching::Remove { id } => {
            watch.remove(id)?;
            if as_json {
                println!("{}", json!({"removed": id}));
            } else {
                println!("no longer watched; what was found is erased");
            }
        }
        Watching::Limit { id, token, amount } => {
            watch.limit(id, &token, &amount)?;
            if as_json {
                println!("{}", json!({"id": id, "token": token, "amount": amount}));
            } else {
                println!("you will be told about this token from {amount} on");
            }
        }
        Watching::Check => {
            ensure!(!watch.networks()?.is_empty(), "nothing is watched");
            drop(watch);
            let done = check(home)?;
            let told: Vec<Event> = done.into_iter().flat_map(|c| c.told).collect();
            show(&told, as_json)?;
            if told.is_empty() && !as_json {
                println!("nothing new");
            }
        }
        Watching::Run { every } => {
            ensure!(!watch.networks()?.is_empty(), "nothing is watched");
            drop(watch);
            if !as_json {
                println!("looking every {every} seconds. Press Ctrl-C to stop.");
            }
            loop {
                match check(home) {
                    Ok(done) => {
                        let told: Vec<Event> = done.into_iter().flat_map(|c| c.told).collect();
                        show(&told, as_json)?;
                        notify(&told);
                    }
                    Err(e) => eprintln!("{e:#}. The next look continues here."),
                }
                std::thread::sleep(Duration::from_secs(every));
            }
        }
        Watching::Events { all } => show(&watch.events(all, 100)?, as_json)?,
        Watching::Service {
            test_network,
            public,
        } => {
            let n = network(test_network);
            if public {
                watch.set_service(n, None)?;
            } else {
                eprintln!("paste the https address of your service for {}:", n.name());
                let mut url = String::new();
                BufReader::new(std::io::stdin().take(1000)).read_line(&mut url)?;
                watch.set_service(n, Some(url.trim()))?;
            }
            if as_json {
                println!("{}", json!({"network": n.number(), "own": !public}));
            } else {
                println!("saved in your private folder on this computer");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, amount: &str, state: &str) -> Event {
        Event {
            id: 1,
            network: 4663,
            name: "savings".into(),
            address: "0xme".into(),
            kind: kind.into(),
            token: "0xtoken".into(),
            symbol: "USDC".into(),
            amount: amount.into(),
            other: "0xother".into(),
            risk: String::new(),
            block: 1,
            transaction: String::new(),
            seen: 0,
            state: state.into(),
            alert: true,
        }
    }

    #[test]
    fn sentences() {
        assert_eq!(
            sentence(&event("received", "5", "new")),
            "savings received 5 USDC from 0xother"
        );
        assert!(sentence(&event("may spend", "all", "new")).contains("spend ALL USDC of savings"));
        assert!(sentence(&event("sent", "5", "reversed")).starts_with("taken back"));
    }

    #[test]
    fn a_name_cannot_become_a_command() {
        let s = script("a\" \n& (do shell script \"x\") \\");
        assert_eq!(
            s,
            "display notification \"a\\\" & (do shell script \\\"x\\\") \\\\\" with title \"Langrad\"\n"
        );
    }
}

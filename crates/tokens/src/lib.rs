//! Reads a token on Robinhood Chain and says who holds it, who launched it and
//! what does not fit the rules of the user. Everything is added up here from
//! the transfers in the chain. It gives no advice and never says "safe".

pub mod judge;
pub mod launch;
mod rules;

pub use rules::{Check, Measured, NAMES, Rules};

use anyhow::{Context, Result, bail, ensure};
use chain::{
    node::{Ask, Node, Refused},
    value::{address, decimal, number, padded, shown, symbol, topic, unpadded},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    thread,
    time::Duration,
};

/// Parts of the launchpad Pons, from its documentation (29 December 2026)
const FACTORY: &str = "0x134216de473810945cd63d6c874e7a5c42e64ced";
/// Its newer launches, where a contract sells the tokens until enough were
/// sold. The event and its parts, token, sale and creator, were read from
/// launches in the chain.
const SALES: &str = "0x7ed598bcef8bd9edd8c97a195c6d13f40801ec7e";
const SOLD_BY: &str = "0x8d4aad4953d0ca700d468f3753aa14432d1b35b43ec6409f051fb6aa43a89607";
const HOOK: &str = "0xb496109611aafb4f4b3792fff19f7bc80e5d65cc";
const EXECUTOR: &str = "0xf4448c66031f84937c3393a046e003fc96fac03e";
const LOCKER: &str = "0xa147624fd91da5586ed01506ddf598888e7a4631";
const VAULT: &str = "0x18cdff81e5ae2a3ea6833f4b67450c6fdce6e980";
const ESCROW: &str = "0xbb7cfc31ce0f041d8c63c6a21d8c1076e29ee95c";
/// Where all pools keep their tokens, and who holds the papers of a pool.
/// Both were read from launches in the chain.
const POOL: &str = "0x8366a39cc670b4001a1121b8f6a443a643e40951";
const POSITIONS: &str = "0x58daec3116aae6d93017baaea7749052e8a04fa7";
const ZERO: &str = "0x0000000000000000000000000000000000000000";
const DEAD: &str = "0x000000000000000000000000000000000000dead";
const IMPLEMENTATION: &str = "0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc";
const LAUNCHED: &str = "TokenLaunchedInstant(address,address,address,uint256,uint256,int24)";

/// Blocks the public service looks through at once
const WIDEST: u64 = 10_000_000;
const NARROWEST: u64 = 500;
/// More would take too long and too much memory.
const MOST_TRANSFERS: usize = 200_000;
/// About the first twelve seconds of a token
const EARLY: u64 = 100;
/// Of the largest holders, this many are looked at closely.
const CLOSELY: usize = 20;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Holder {
    pub address: String,
    /// Percent of all tokens
    pub share: f64,
    /// wallet, contract, creator, pool, sale, locked, launchpad or burned
    pub kind: &'static str,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Creator {
    pub address: String,
    /// Percent it holds now, and percent it ever sent away: sold, or given to
    /// another wallet, which may be its own
    pub holds: f64,
    pub sent: f64,
    /// Other tokens it launched in the last blocks looked at, about 13 days
    pub other_launches: usize,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Report {
    pub token: String,
    pub symbol: String,
    /// The report is the same for everybody who asks for this block.
    pub block: u64,
    pub supply: String,
    pub transfers: usize,
    pub holders: usize,
    pub top: Vec<Holder>,
    pub creator: Option<Creator>,
    /// Wallets that sent this token to each other, with their common share
    pub groups: Vec<(Vec<String>, f64)>,
    /// Percent still held by those who got it within the first seconds
    pub early: f64,
    /// Percent in the pool, or not sold yet by the launchpad
    pub pool: f64,
    /// Whether the papers of the pool are locked; unknown for tokens that did
    /// not come from the launchpad
    pub pool_locked: Option<bool>,
    /// Who controls the contract, if it says so
    pub owner: Option<String>,
    pub code_can_change: bool,
    pub made_later: bool,
    /// What could not be read
    pub unknown: Vec<String>,
}

#[derive(Clone, Debug)]
struct Transfer {
    block: u64,
    index: u64,
    from: String,
    to: String,
    amount: u128,
}

/// Asks again after a pause when the service is busy or a connection breaks.
/// One report needs many questions, and the public service limits them.
struct Patient<'a>(&'a dyn Node);

impl Node for Patient<'_> {
    fn ask(&self, q: &Ask) -> Result<Value> {
        let mut pause = Duration::from_secs(1);
        loop {
            match self.0.ask(q) {
                Err(e) if !e.is::<Refused>() && pause < Duration::from_secs(16) => {
                    thread::sleep(pause);
                    pause *= 2;
                }
                answer => return answer,
            }
        }
    }
}

fn whole(v: &Value) -> Result<u64> {
    let text = v.as_str().context("the chain service left something out")?;
    Ok(u64::try_from(number(text)?)?)
}

fn selector(function: &str) -> String {
    topic(function)[..10].to_string()
}

/// `None` if the contract has no such function
fn read(node: &dyn Node, to: &str, data: &str) -> Result<Option<String>> {
    match node.ask(&Ask::Read(to, data)) {
        Ok(v) => Ok(v.as_str().filter(|t| t.len() >= 66).map(str::to_string)),
        Err(e) if e.is::<Refused>() => Ok(None),
        Err(e) => Err(e),
    }
}

/// All events that fit, oldest first. `each` can end the search with an error.
fn events(
    node: &dyn Node,
    contract: &str,
    topics: &Value,
    from: u64,
    to: u64,
    mut each: impl FnMut(&Value) -> Result<()>,
) -> Result<()> {
    let contract = [contract.to_string()];
    let (mut at, mut width) = (from, WIDEST);
    while at <= to {
        let end = to.min(at + width - 1);
        let ask = Ask::Logs {
            from: at,
            to: end,
            contracts: Some(&contract),
            topics: topics.clone(),
        };
        let found = match node.ask(&ask) {
            Err(e) if e.is::<Refused>() && width > NARROWEST => {
                width = (width.min(end - at + 1) / 2).max(NARROWEST);
                continue;
            }
            found => found?,
        };
        let found = found.as_array().context("the chain service gave no list")?;
        found.iter().try_for_each(&mut each)?;
        at = end + 1;
        // Later blocks may be emptier.
        width = (width * 2).min(WIDEST);
    }
    Ok(())
}

fn transfers(node: &dyn Node, token: &str, to: u64) -> Result<Vec<Transfer>> {
    let mut all = Vec::new();
    let topics = json!([[topic("Transfer(address,address,uint256)")]]);
    events(node, token, &topics, 0, to, |l| {
        let t = l["topics"].as_array().context("an event without topics")?;
        ensure!(
            t.len() == 3,
            "this is a contract for unique items, not a token"
        );
        ensure!(
            all.len() < MOST_TRANSFERS,
            "this token has more than {MOST_TRANSFERS} transfers, which is too much to add up here"
        );
        let word = |v: &Value| unpadded(v.as_str().unwrap_or(""));
        all.push(Transfer {
            block: whole(&l["blockNumber"])?,
            index: whole(&l["logIndex"])?,
            from: word(&t[1])?,
            to: word(&t[2])?,
            amount: number(l["data"].as_str().unwrap_or(""))
                .context("this token has amounts too large to add up here")?,
        });
        Ok(())
    })?;
    all.sort_by_key(|t| (t.block, t.index));
    Ok(all)
}

/// Which part of the machinery an address is, if any
fn machinery(a: &str) -> Option<&'static str> {
    match a {
        ZERO | DEAD => Some("burned"),
        POOL => Some("pool"),
        LOCKER => Some("locked"),
        FACTORY | SALES | HOOK | EXECUTOR | VAULT | ESCROW => Some("launchpad"),
        _ => None,
    }
}

/// Wallets joined by direct transfers. Machinery and contracts join nobody:
/// a pool sends to everyone.
fn joined(
    all: &[Transfer],
    holds: &HashMap<String, u128>,
    skip: &BTreeSet<String>,
) -> Vec<Vec<String>> {
    let plain = |a: &String| {
        holds.get(a).is_some_and(|b| *b > 0) && machinery(a).is_none() && !skip.contains(a)
    };
    let mut boss: BTreeMap<String, String> = BTreeMap::new();
    fn head(boss: &BTreeMap<String, String>, a: &str) -> String {
        let mut a = a.to_string();
        while let Some(up) = boss.get(&a).filter(|u| **u != a) {
            a = up.clone();
        }
        a
    }
    for t in all.iter().filter(|t| t.from != t.to && t.amount > 0) {
        if plain(&t.from) && plain(&t.to) {
            let (a, b) = (head(&boss, &t.from), head(&boss, &t.to));
            boss.entry(t.from.clone()).or_insert_with(|| a.clone());
            boss.entry(t.to.clone()).or_insert_with(|| b.clone());
            boss.insert(a.clone(), a.clone());
            boss.insert(b, a);
        }
    }
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for a in boss.keys() {
        groups.entry(head(&boss, a)).or_default().push(a.clone());
    }
    groups.into_values().filter(|g| g.len() > 1).collect()
}

/// Looks at a token as it was at `block`, or now. The chain service sees which
/// token is asked about.
pub fn look(node: &dyn Node, token: &str, block: Option<u64>) -> Result<Report> {
    let node = &Patient(node);
    let token = address(token)?;
    let latest = whole(&node.ask(&Ask::Block("latest"))?["number"])?;
    let block = block.unwrap_or(latest);
    ensure!(block <= latest, "the chain has only {latest} blocks so far");
    let code = node.ask(&Ask::Code(&token))?;
    ensure!(
        code.as_str().is_some_and(|c| c.len() > 2),
        "there is no contract at this address on Robinhood Chain"
    );
    let all = transfers(node, &token, block)?;
    let Some(first) = all.first() else {
        bail!("this contract has moved no tokens up to block {block}");
    };
    let first = first.block;

    let mut holds: HashMap<String, u128> = HashMap::new();
    let mut unknown = Vec::new();
    let (mut supply, mut made_later, mut odd) = (0u128, false, false);
    let mut since: HashMap<String, u64> = HashMap::new();
    for t in &all {
        if t.from == ZERO {
            supply = supply
                .checked_add(t.amount)
                .context("this token has amounts too large to add up here")?;
            made_later |= t.block > first;
        } else {
            let b = holds.entry(t.from.clone()).or_default();
            odd |= *b < t.amount;
            *b = b.saturating_sub(t.amount);
        }
        if t.to == ZERO {
            supply = supply.saturating_sub(t.amount);
        } else {
            let b = holds.entry(t.to.clone()).or_default();
            *b = b.saturating_add(t.amount);
            since.entry(t.to.clone()).or_insert(t.block);
        }
    }
    if odd {
        unknown.push(
            "its transfers do not add up, so it changes balances in another way and the shares below can be wrong"
                .to_string(),
        );
    }
    ensure!(supply > 0, "all of this token was destroyed");
    let share = |amount: u128| amount as f64 / supply as f64 * 100.0;

    // Who launched it
    let at = (first, first.saturating_add(10).min(latest));
    let launch = launches(node, Some(&token), None, at)?.pop();
    let mut pool_locked = None;
    let mut creator = None;
    if let Some(l) = &launch {
        let recent = (latest.saturating_sub(WIDEST - 1), block);
        let others = launches(node, None, Some(&l.creator), recent)?;
        let sent = all
            .iter()
            .filter(|t| t.from == l.creator && t.to != l.creator)
            .fold(0u128, |a, t| a.saturating_add(t.amount));
        creator = Some(Creator {
            holds: share(holds.get(&l.creator).copied().unwrap_or(0)),
            sent: share(sent),
            other_launches: others.iter().filter(|o| o.token != token).count(),
            address: l.creator.clone(),
        });
        if let Some(n) = &l.paper {
            let ask = format!("{}{n}", selector("ownerOf(uint256)"));
            let holder = read(node, POSITIONS, &ask)?.and_then(|w| unpadded(&w).ok());
            pool_locked = holder.map(|h| [LOCKER, DEAD, ZERO].contains(&h.as_str()));
        }
    } else {
        unknown.push("who launched it: it did not come from the launchpad Pons".into());
    }
    if pool_locked.is_none() {
        unknown.push("whether its pool can be emptied".into());
    }
    let sale = launch.and_then(|l| l.sale);
    let machinery = |a: &str| {
        if sale.as_deref() == Some(a) {
            Some("sale")
        } else {
            machinery(a)
        }
    };

    let mut order: Vec<(&String, u128)> = holds
        .iter()
        .filter(|(_, b)| **b > 0)
        .map(|(a, b)| (a, *b))
        .collect();
    order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut contracts = BTreeSet::new();
    let mut top = Vec::new();
    for (a, b) in order.iter().take(CLOSELY) {
        let kind = match machinery(a) {
            Some(k) => k,
            None if creator.as_ref().is_some_and(|c| c.address == **a) => "creator",
            None => {
                let code = node.ask(&Ask::Code(a))?;
                let code = code.as_str().unwrap_or("0x");
                // A wallet that lends its address to a program is a wallet.
                if code.len() > 2 && !code.starts_with("0xef0100") {
                    contracts.insert((*a).clone());
                    "contract"
                } else {
                    "wallet"
                }
            }
        };
        top.push(Holder {
            address: (*a).clone(),
            share: share(*b),
            kind,
        });
    }
    let held = |a: &str| holds.get(a).copied().unwrap_or(0);
    // It sells to everyone, so it joins nobody.
    contracts.extend(sale.clone());
    let mut groups: Vec<(Vec<String>, f64)> = joined(&all, &holds, &contracts)
        .into_iter()
        .map(|g| {
            let sum = g.iter().fold(0u128, |s, a| s.saturating_add(held(a)));
            (g, share(sum))
        })
        .collect();
    groups.sort_by(|a, b| b.1.total_cmp(&a.1));
    let is_creator = |a: &str| creator.as_ref().is_some_and(|c| c.address == a);
    let early = order
        .iter()
        .filter(|(a, _)| machinery(a).is_none() && !is_creator(a) && !contracts.contains(*a))
        .filter(|(a, _)| since.get(*a).is_some_and(|b| *b <= first + EARLY))
        .fold(0u128, |s, (_, b)| s.saturating_add(*b));

    let owner = read(node, &token, &selector("owner()"))?
        .and_then(|w| unpadded(&w).ok())
        .filter(|o| ![ZERO, DEAD].contains(&o.as_str()));
    let slot = node.ask(&Ask::Slot(&token, IMPLEMENTATION))?;
    let code_can_change = slot
        .as_str()
        .is_some_and(|s| s.trim_start_matches("0x").bytes().any(|b| b != b'0'));
    let places = read(node, &token, &selector("decimals()"))?
        .and_then(|w| number(&w).ok())
        .filter(|p| *p <= 30)
        .unwrap_or(0) as usize;
    let name = read(node, &token, &selector("symbol()"))?
        .and_then(|w| symbol(&w))
        .unwrap_or_default();
    if block < latest {
        unknown.push(
            "who controlled the contract at that block: owner, code and pool papers are as of now"
                .into(),
        );
    }
    groups.truncate(5);
    Ok(Report {
        holders: order.iter().filter(|(a, _)| machinery(a).is_none()).count(),
        early: share(early),
        pool: share(held(POOL).saturating_add(sale.as_deref().map_or(0, held))),
        supply: shown(&decimal(&format!("{supply:x}"))?, places),
        transfers: all.len(),
        symbol: name,
        token,
        block,
        top,
        creator,
        groups,
        pool_locked,
        owner,
        code_can_change,
        made_later,
        unknown,
    })
}

struct Launch {
    token: String,
    creator: String,
    block: u64,
    /// The contract that sells the tokens at first
    sale: Option<String>,
    /// Number of the paper of its pool, a unique item
    paper: Option<String>,
}

/// Launches through both kinds of Pons, oldest first
fn launches(
    node: &dyn Node,
    token: Option<&str>,
    creator: Option<&str>,
    (from, to): (u64, u64),
) -> Result<Vec<Launch>> {
    let only = |a: Option<&str>| a.map_or(Value::Null, |a| json!([padded(a)]));
    let word = |v: &Value| unpadded(v.as_str().unwrap_or(""));
    let mut out = Vec::new();
    let topics = json!([[topic(LAUNCHED)], only(token), only(creator)]);
    events(node, FACTORY, &topics, from, to, |l| {
        out.push(Launch {
            token: word(&l["topics"][1])?,
            creator: word(&l["topics"][2])?,
            block: whole(&l["blockNumber"])?,
            sale: None,
            paper: l["data"]
                .as_str()
                .and_then(|d| d.get(66..130))
                .map(str::to_string),
        });
        Ok(())
    })?;
    let topics = json!([[SOLD_BY], only(token), null, only(creator)]);
    events(node, SALES, &topics, from, to, |l| {
        out.push(Launch {
            token: word(&l["topics"][1])?,
            creator: word(&l["topics"][3])?,
            block: whole(&l["blockNumber"])?,
            sale: Some(word(&l["topics"][2])?),
            paper: None,
        });
        Ok(())
    })?;
    out.sort_by_key(|l| l.block);
    Ok(out)
}

/// Tokens launched through Pons in the last `blocks` blocks, newest first,
/// with the block of their launch
pub fn new_launches(node: &dyn Node, blocks: u64) -> Result<Vec<(String, u64)>> {
    let node = &Patient(node);
    let latest = whole(&node.ask(&Ask::Block("latest"))?["number"])?;
    let all = launches(node, None, None, (latest.saturating_sub(blocks), latest))?;
    Ok(all.into_iter().rev().map(|l| (l.token, l.block)).collect())
}

#[cfg(test)]
mod tests;

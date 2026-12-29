//! Watches public addresses on Robinhood Chain and tells about what matters:
//! transfers, permissions to spend, and changed contracts. It only reads. The
//! list and everything found stay in one private file on this computer; the
//! chain service sees which addresses are asked about.
//!
//! A new event can still disappear, because the newest blocks are not final.
//! So everything after the last final block is read again at each check, and
//! an event that is not in the final chain is taken back.

pub mod node;
pub mod value;

use anyhow::{Context, Result, ensure};
use learn::{now, open_private};
use node::{Ask, Network, Node, Refused};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use value::{at_least, decimal, number, padded, pretty, shown, smallest, topic, unpadded};

/// Most addresses to watch on one chain; more would make a check slow.
const MOST: i64 = 50;
/// Blocks to ask for at once. Halved as long as the service refuses.
const WIDEST: u64 = 1_000_000;
const NARROWEST: u64 = 500;
/// Where upgradable contracts keep the address of their code (EIP-1967)
const IMPLEMENTATION: &str = "0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc";
const ETH: usize = 18;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Watched {
    pub id: i64,
    pub network: u64,
    pub address: String,
    pub name: String,
    /// Tell when the ETH of the address changes by this much
    pub eth: String,
    pub balance: Option<String>,
    pub is_contract: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Event {
    pub id: i64,
    pub network: u64,
    pub name: String,
    pub address: String,
    /// received, sent, may spend, may spend all, contract, balance, outgoing, code
    pub kind: String,
    pub token: String,
    pub symbol: String,
    pub amount: String,
    /// The other address, if there is one
    pub other: String,
    /// What to be careful about
    pub risk: String,
    pub block: u64,
    pub transaction: String,
    /// When this computer saw it, in seconds since 1970
    pub seen: i64,
    /// new, final, or reversed
    pub state: String,
    pub alert: bool,
}

#[derive(Default, Debug, PartialEq)]
pub struct Checked {
    pub block: u64,
    /// Worth telling now, reversed ones included. Each is told only once.
    pub told: Vec<Event>,
}

pub struct Watch(Connection);

/// Something found in the chain, before it is saved
struct Found {
    key: String,
    watch: i64,
    kind: &'static str,
    token: String,
    /// Whole number of the smallest unit
    amount: String,
    other: String,
    block: u64,
    transaction: String,
}

/// Prepared once, because the numbers of events must be computed.
struct Topics {
    transfer: String,
    approval: String,
    approval_all: String,
    contract: BTreeMap<String, &'static str>,
}

impl Topics {
    fn new() -> Self {
        let contract = [
            ("Upgraded(address)", "new code"),
            ("BeaconUpgraded(address)", "new code"),
            ("AdminChanged(address,address)", "new administrator"),
            ("OwnershipTransferred(address,address)", "new owner"),
            ("Paused(address)", "paused"),
            ("Unpaused(address)", "running again"),
        ];
        Self {
            transfer: topic("Transfer(address,address,uint256)"),
            approval: topic("Approval(address,address,uint256)"),
            approval_all: topic("ApprovalForAll(address,address,bool)"),
            contract: contract.map(|(e, what)| (topic(e), what)).into(),
        }
    }
}

fn text(v: &Value) -> Result<&str> {
    v.as_str().context("the chain service left something out")
}

fn whole(v: &Value) -> Result<u64> {
    Ok(u64::try_from(number(text(v)?)?)?)
}

impl Watch {
    pub fn open(home: &Path) -> Result<Self> {
        Ok(Self(open_private(
            &home.join("watch.db"),
            &["CREATE TABLE watched (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     network INTEGER NOT NULL,
                     address TEXT NOT NULL,
                     name TEXT NOT NULL,
                     eth TEXT NOT NULL,
                     since INTEGER,
                     balance TEXT,
                     told_balance TEXT,
                     sent INTEGER,
                     code TEXT,
                     UNIQUE (network, address)
                 );
                 CREATE TABLE limits (
                     watch INTEGER NOT NULL REFERENCES watched (id) ON DELETE CASCADE,
                     token TEXT NOT NULL,
                     amount TEXT NOT NULL,
                     PRIMARY KEY (watch, token)
                 );
                 CREATE TABLE events (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     key TEXT NOT NULL UNIQUE,
                     watch INTEGER NOT NULL REFERENCES watched (id) ON DELETE CASCADE,
                     kind TEXT NOT NULL,
                     token TEXT NOT NULL,
                     symbol TEXT NOT NULL,
                     amount TEXT NOT NULL,
                     other TEXT NOT NULL,
                     risk TEXT NOT NULL,
                     block INTEGER NOT NULL,
                     tx TEXT NOT NULL,
                     seen INTEGER NOT NULL,
                     state TEXT NOT NULL,
                     alert INTEGER NOT NULL
                 );
                 CREATE TABLE tokens (
                     network INTEGER NOT NULL,
                     address TEXT NOT NULL,
                     symbol TEXT NOT NULL,
                     places INTEGER,
                     PRIMARY KEY (network, address)
                 );
                 CREATE TABLE networks (
                     network INTEGER PRIMARY KEY,
                     service TEXT,
                     scanned INTEGER
                 );"],
        )?))
    }

    /// Start watching. What happened before is not looked up.
    pub fn add(&self, network: Network, address: &str, name: &str, eth: &str) -> Result<i64> {
        let address = value::address(address)?;
        let name = name.trim();
        ensure!(
            !name.is_empty() && name.chars().count() <= 40 && !name.chars().any(char::is_control),
            "give the address a name of at most 40 letters"
        );
        // A recovery phrase could be typed into the wrong field.
        ensure!(
            name.split_whitespace().count() < 12,
            "this name is too long"
        );
        let eth = shown(&smallest(eth, ETH)?, ETH);
        let (count, known): (i64, bool) = self.0.query_row(
            "SELECT count(*), coalesce(max(address = ?2), 0) FROM watched WHERE network = ?1",
            params![network.number() as i64, address],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        ensure!(!known, "this address is already watched");
        ensure!(count < MOST, "at most {MOST} addresses can be watched");
        self.0.execute(
            "INSERT INTO watched (network, address, name, eth) VALUES (?1, ?2, ?3, ?4)",
            params![network.number() as i64, address, name, eth],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    /// Stop watching and erase everything found about the address.
    pub fn remove(&self, id: i64) -> Result<()> {
        let n = self
            .0
            .execute("DELETE FROM watched WHERE id = ?1", params![id])?;
        ensure!(n == 1, "address {id} is not watched");
        Ok(())
    }

    /// Tell about a token only from this amount on
    pub fn limit(&self, id: i64, token: &str, amount: &str) -> Result<()> {
        let token = value::address(token)?;
        ensure!(
            self.list()?.iter().any(|w| w.id == id),
            "address {id} is not watched"
        );
        let amount = shown(&smallest(amount, 30)?, 30);
        self.0.execute(
            "INSERT OR REPLACE INTO limits (watch, token, amount) VALUES (?1, ?2, ?3)",
            params![id, token, amount],
        )?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<Watched>> {
        let mut q = self.0.prepare(
            "SELECT id, network, address, name, eth, balance, coalesce(code, '') NOT IN ('', '0x')
             FROM watched ORDER BY id",
        )?;
        let rows = q.query_map([], |r| {
            Ok(Watched {
                id: r.get(0)?,
                network: r.get::<_, i64>(1)? as u64,
                address: pretty(&r.get::<_, String>(2)?),
                name: r.get(3)?,
                eth: r.get(4)?,
                balance: r.get::<_, Option<String>>(5)?.map(|b| shown(&b, ETH)),
                is_contract: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Newest first. Without `all`, only what was worth telling.
    pub fn events(&self, all: bool, most: usize) -> Result<Vec<Event>> {
        self.select(
            "?1 OR e.alert ORDER BY e.id DESC LIMIT ?2",
            params![all, most as i64],
        )
    }

    fn select(&self, which: &str, p: impl rusqlite::Params) -> Result<Vec<Event>> {
        let mut q = self.0.prepare(&format!(
            "SELECT e.id, w.network, w.name, w.address, e.kind, e.token, e.symbol, e.amount,
                    e.other, e.risk, e.block, e.tx, e.seen, e.state, e.alert
             FROM events e JOIN watched w ON w.id = e.watch WHERE {which}"
        ))?;
        let nice = |a: String| if a.is_empty() { a } else { pretty(&a) };
        let rows = q.query_map(p, |r| {
            Ok(Event {
                id: r.get(0)?,
                network: r.get::<_, i64>(1)? as u64,
                name: r.get(2)?,
                address: nice(r.get(3)?),
                kind: r.get(4)?,
                token: nice(r.get(5)?),
                symbol: r.get(6)?,
                amount: r.get(7)?,
                other: nice(r.get(8)?),
                risk: r.get(9)?,
                block: r.get::<_, i64>(10)? as u64,
                transaction: r.get(11)?,
                seen: r.get(12)?,
                state: r.get(13)?,
                alert: r.get(14)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Use another chain service, or the public one again.
    pub fn set_service(&self, network: Network, url: Option<&str>) -> Result<()> {
        if let Some(url) = url {
            node::Service::new(url)?;
        }
        self.0.execute(
            "INSERT INTO networks (network, service) VALUES (?1, ?2)
             ON CONFLICT (network) DO UPDATE SET service = ?2",
            params![network.number() as i64, url],
        )?;
        Ok(())
    }

    pub fn service(&self, network: Network) -> Result<String> {
        let own: Option<Option<String>> = self
            .0
            .query_row(
                "SELECT service FROM networks WHERE network = ?1",
                params![network.number() as i64],
                |r| r.get(0),
            )
            .optional()?;
        Ok(own.flatten().unwrap_or_else(|| network.service().into()))
    }

    /// The networks with something to watch
    pub fn networks(&self) -> Result<Vec<Network>> {
        let used: BTreeSet<u64> = self.list()?.iter().map(|w| w.network).collect();
        used.into_iter().map(Network::from_number).collect()
    }

    /// Look at everything new on one chain. Interrupted at any point, the next
    /// check continues without telling anything twice.
    pub fn check(&mut self, network: Network, node: &dyn Node) -> Result<Checked> {
        let chain = whole(&node.ask(&Ask::ChainNumber)?)?;
        ensure!(
            chain == network.number(),
            "this service is for chain {chain}, not for {} ({})",
            network.name(),
            network.number()
        );
        let height = |tag| -> Result<u64> { whole(&node.ask(&Ask::Block(tag))?["number"]) };
        let last_final = height("finalized")?;
        let latest = height("latest")?;
        ensure!(
            last_final <= latest,
            "the chain service contradicts itself; the next check tries again"
        );
        let n = network.number() as i64;
        let newest: i64 = self
            .0
            .query_row("SELECT coalesce(max(id), 0) FROM events", [], |r| r.get(0))?;

        self.states(network, node, latest)?;
        self.0.execute(
            "UPDATE watched SET since = ?2 WHERE network = ?1 AND since IS NULL",
            params![n, latest as i64 + 1],
        )?;
        self.0.execute(
            "INSERT INTO networks (network, scanned) VALUES (?1, ?2)
             ON CONFLICT (network) DO UPDATE SET scanned = coalesce(scanned, ?2)",
            params![n, last_final as i64],
        )?;
        // Not further back than the first address needs, nor than anything
        // that is not final yet.
        let start: i64 = self.0.query_row(
            "SELECT max(min((SELECT scanned + 1 FROM networks WHERE network = ?1),
                    coalesce((SELECT min(block) FROM events JOIN watched w ON w.id = watch
                              WHERE w.network = ?1 AND state = 'new'), 1 << 60)),
                    coalesce((SELECT min(since) FROM watched WHERE network = ?1), 0))",
            params![n],
            |r| r.get(0),
        )?;

        let topics = Topics::new();
        let mut keys = BTreeSet::new();
        let (mut from, mut width) = (start as u64, WIDEST);
        while from <= latest {
            let to = latest.min(from + width - 1);
            let found = match self.search(network, node, &topics, from, to) {
                Err(e) if e.is::<Refused>() && width > NARROWEST => {
                    width = (width.min(to - from + 1) / 2).max(NARROWEST);
                    continue;
                }
                found => found?,
            };
            // Asking for names of tokens can take long, so it comes first.
            for f in &found {
                self.learn_token(network, node, &f.token)?;
            }
            let tx = self.0.transaction()?;
            for f in found {
                save(&tx, network, &f)?;
                keys.insert(f.key);
            }
            tx.execute(
                "UPDATE networks SET scanned = max(scanned, ?2) WHERE network = ?1",
                params![n, to.min(last_final) as i64],
            )?;
            tx.commit()?;
            from = to + 1;
        }

        // Everything new was read again above. What is missing although its
        // block is final by now did not happen.
        let mut reversed = Vec::new();
        for (id, key, alert) in self.unsettled(n, last_final)? {
            let state = if keys.contains(&key) {
                "final"
            } else {
                "reversed"
            };
            self.0.execute(
                "UPDATE events SET state = ?2 WHERE id = ?1",
                params![id, state],
            )?;
            if state == "reversed" && alert && id <= newest {
                reversed.push(id);
            }
        }
        let mut told = self.select(
            "w.network = ?1 AND e.id > ?2 AND e.alert AND e.state != 'reversed' ORDER BY e.id",
            params![n, newest],
        )?;
        for id in reversed {
            told.extend(self.select("e.id = ?1", params![id])?);
        }
        Ok(Checked {
            block: latest,
            told,
        })
    }

    fn unsettled(&self, network: i64, last_final: u64) -> Result<Vec<(i64, String, bool)>> {
        let mut q = self.0.prepare(
            "SELECT e.id, e.key, e.alert FROM events e JOIN watched w ON w.id = e.watch
             WHERE w.network = ?1 AND e.state = 'new' AND e.block <= ?2",
        )?;
        let rows = q.query_map(params![network, last_final as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What an address is now: its ETH, how much it sent, and its code. ETH
    /// moves without leaving an event, so only the difference can be seen.
    fn states(&mut self, network: Network, node: &dyn Node, block: u64) -> Result<()> {
        type Row = (
            i64,
            String,
            String,
            Option<String>,
            Option<i64>,
            Option<String>,
        );
        let rows: Vec<Row> = {
            let mut q = self.0.prepare(
                "SELECT id, address, eth, told_balance, sent, code FROM watched WHERE network = ?1",
            )?;
            let rows = q.query_map(params![network.number() as i64], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (id, address, eth, told, sent, code) in rows {
            let balance = number(text(&node.ask(&Ask::Balance(&address))?)?)?;
            let sent_now = whole(&node.ask(&Ask::Sent(&address))?)? as i64;
            let program = text(&node.ask(&Ask::Code(&address))?)?.to_string();
            let code_now = if program == "0x" {
                program
            } else {
                let slot = node.ask(&Ask::Slot(&address, IMPLEMENTATION))?;
                topic(&format!("{program}{}", text(&slot)?))
            };
            let limit: u128 = smallest(&eth, ETH)?.parse()?;
            let before: Option<u128> = told.as_deref().map(str::parse).transpose()?;
            let moved = before.map_or(0, |b| b.abs_diff(balance));
            let tell = moved > 0 && moved >= limit;

            let tx = self.0.transaction()?;
            let note = |kind: &str, amount: String, risk: &str| {
                tx.execute(
                    "INSERT INTO events (key, watch, kind, token, symbol, amount, other, risk,
                                         block, tx, seen, state, alert)
                     VALUES (?1, ?2, ?3, '', '', ?4, '', ?5, ?6, '', ?7, 'final', 1)
                     ON CONFLICT (key) DO NOTHING",
                    params![
                        format!("{id}:{kind}:{block}"),
                        id,
                        kind,
                        amount,
                        risk,
                        block as i64,
                        now()?
                    ],
                )?;
                anyhow::Ok(())
            };
            if tell {
                let sign = if before < Some(balance) { "+" } else { "-" };
                let amount = shown(&moved.to_string(), ETH);
                note("balance", format!("{sign}{amount}"), "")?;
            }
            if sent.is_some_and(|s| s < sent_now) {
                let more = sent_now - sent.unwrap_or(0);
                note("outgoing", more.to_string(), "")?;
            }
            if code.as_ref().is_some_and(|c| *c != code_now) {
                let was_wallet = code.as_deref() == Some("0x");
                let risk = if was_wallet {
                    "wallet has code"
                } else {
                    "code"
                };
                note("code", String::new(), risk)?;
            }
            let base = if tell || before.is_none() {
                balance.to_string()
            } else {
                told.unwrap_or_default()
            };
            tx.execute(
                "UPDATE watched SET balance = ?2, told_balance = ?3, sent = ?4, code = ?5
                 WHERE id = ?1",
                params![id, balance.to_string(), base, sent_now, code_now],
            )?;
            tx.commit()?;
        }
        Ok(())
    }

    fn search(
        &self,
        network: Network,
        node: &dyn Node,
        t: &Topics,
        from: u64,
        to: u64,
    ) -> Result<Vec<Found>> {
        let mut q = self.0.prepare(
            "SELECT id, address, since, code NOT IN ('', '0x') FROM watched WHERE network = ?1",
        )?;
        let rows = q.query_map(params![network.number() as i64], |r| {
            let who: (i64, i64) = (r.get(0)?, r.get(2)?);
            Ok((r.get::<_, String>(1)?, who, r.get(3)?))
        })?;
        let all: Vec<(String, (i64, i64), bool)> = rows.collect::<rusqlite::Result<_>>()?;
        if all.is_empty() {
            return Ok(vec![]);
        }
        let contracts: Vec<String> = all.iter().filter(|w| w.2).map(|w| w.0.clone()).collect();
        let words: Vec<String> = all.iter().map(|w| padded(&w.0)).collect();
        let who: BTreeMap<String, (i64, i64)> = all.into_iter().map(|w| (w.0, w.1)).collect();
        let ask = |contracts, topics| {
            node.ask(&Ask::Logs {
                from,
                to,
                contracts,
                topics,
            })
        };
        let mut logs = vec![
            ask(
                None,
                json!([[t.transfer, t.approval, t.approval_all], words]),
            )?,
            ask(None, json!([[t.transfer], null, words]))?,
        ];
        if !contracts.is_empty() {
            let kinds: Vec<_> = t.contract.keys().collect();
            logs.push(ask(Some(&contracts), json!([kinds]))?);
        }

        // By place in the chain, so that a log returned twice counts once.
        let mut unique = BTreeMap::new();
        for l in &logs {
            for l in l.as_array().context("the chain service gave no list")? {
                unique.insert((whole(&l["blockNumber"])?, whole(&l["logIndex"])?), l);
            }
        }
        let mut found = Vec::new();
        let mut same: BTreeMap<String, u32> = BTreeMap::new();
        for ((block, _), l) in unique {
            for (address, kind, amount, other) in read(l, t, &who)? {
                let (watch, since) = who[&address];
                if (block as i64) < since {
                    continue;
                }
                let token = text(&l["address"])?.to_lowercase();
                let transaction = text(&l["transactionHash"])?.to_string();
                ensure!(
                    transaction.len() == 66
                        && transaction[2..].bytes().all(|b| b.is_ascii_hexdigit()),
                    "the chain service gave a wrong transaction"
                );
                // The block is not part of it: a transaction can move to
                // another block, and is still the same one.
                let base = format!("{watch}:{transaction}:{kind}:{token}:{other}:{amount}");
                let times = same.entry(base.clone()).or_default();
                *times += 1;
                found.push(Found {
                    key: format!("{base}:{times}"),
                    watch,
                    kind,
                    token,
                    amount,
                    other,
                    block,
                    transaction,
                });
            }
        }
        Ok(found)
    }

    fn learn_token(&self, network: Network, node: &dyn Node, token: &str) -> Result<()> {
        let n = network.number() as i64;
        let known = self
            .0
            .prepare_cached("SELECT 1 FROM tokens WHERE network = ?1 AND address = ?2")?
            .exists(params![n, token])?;
        if known {
            return Ok(());
        }
        // Not every contract has a name or places after the point. Only a
        // refusal means that; a broken connection is tried again later.
        let ask = |function: &str| match node.ask(&Ask::Read(token, &topic(function)[..10])) {
            Err(e) if e.is::<Refused>() => Ok(String::new()),
            answer => anyhow::Ok(text(&answer?)?.to_string()),
        };
        let symbol = value::symbol(&ask("symbol()")?).unwrap_or_default();
        let places = number(&ask("decimals()")?)
            .ok()
            .filter(|p| *p <= 30)
            .map(|p| p as i64);
        self.0.execute(
            "INSERT OR IGNORE INTO tokens VALUES (?1, ?2, ?3, ?4)",
            params![n, token, symbol, places],
        )?;
        Ok(())
    }
}

/// What one log means for the watched addresses: address, kind, amount, other
type Meaning = (String, &'static str, String, String);

fn read(l: &Value, t: &Topics, who: &BTreeMap<String, (i64, i64)>) -> Result<Vec<Meaning>> {
    let topics: Vec<&str> = l["topics"]
        .as_array()
        .context("a log without topics")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let data = l["data"].as_str().unwrap_or("0x");
    let mut out = Vec::new();
    let Some(first) = topics.first() else {
        return Ok(out);
    };
    if let Some(what) = t.contract.get(*first) {
        let contract = text(&l["address"])?.to_lowercase();
        if who.contains_key(&contract) {
            let last = topics.last().filter(|_| topics.len() > 1);
            let other = last.map(|w| unpadded(w)).transpose()?.unwrap_or_default();
            out.push((contract, *what, String::new(), other));
        }
        return Ok(out);
    }
    if topics.len() < 3 {
        return Ok(out); // not in the usual form
    }
    let (a, b) = (unpadded(topics[1])?, unpadded(topics[2])?);
    // With a fourth topic it is one unique item, and that is its number.
    let item = topics.len() == 4;
    // Anyone can write a contract with strange logs, so only one word is read.
    let word = data.get(..66).unwrap_or(data);
    let amount = || {
        if item {
            Ok("item".to_string())
        } else {
            decimal(word)
        }
    };
    if *first == t.transfer {
        for (own, kind, other) in [(&a, "sent", &b), (&b, "received", &a)] {
            if who.contains_key(own) {
                out.push((own.clone(), kind, amount()?, other.clone()));
            }
        }
    } else if who.contains_key(&a) {
        let (kind, amount) = if *first == t.approval_all {
            let on = decimal(word)? != "0";
            ("may spend all", if on { "all" } else { "0" }.to_string())
        } else {
            ("may spend", amount()?)
        };
        out.push((a, kind, amount, b));
    }
    Ok(out)
}

/// Save a new event, and decide whether it is worth telling.
fn save(tx: &rusqlite::Transaction, network: Network, f: &Found) -> Result<()> {
    let n = network.number() as i64;
    let (symbol, places): (String, Option<i64>) = tx.query_row(
        "SELECT symbol, places FROM tokens WHERE network = ?1 AND address = ?2",
        params![n, f.token],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let is_number = f.amount.bytes().all(|b| b.is_ascii_digit()) && !f.amount.is_empty();
    let zero = f.amount == "0";
    // Half of the largest number and more means "everything, for ever".
    let unlimited = is_number && f.amount.len() >= 77;
    let amount = match (is_number, places) {
        (true, _) if unlimited && f.kind == "may spend" => "all".to_string(),
        (true, Some(p)) => shown(&f.amount, p as usize),
        _ => f.amount.clone(),
    };
    let (risk, alert) = match f.kind {
        "may spend" | "may spend all" => {
            let told: bool = tx
                .prepare_cached(
                    "SELECT 1 FROM events WHERE watch = ?1 AND kind = ?2 AND token = ?3
                     AND other = ?4 AND alert AND key != ?5",
                )?
                .exists(params![f.watch, f.kind, f.token, f.other, f.key])?;
            let all = amount == "all";
            let risk = match (zero, all) {
                (true, _) => "",
                (_, true) => "can take everything",
                _ => "can take tokens",
            };
            (risk, !zero && (all || !told))
        }
        "sent" | "received" if zero => ("zero amount", false),
        "sent" | "received" => {
            let limit: Option<String> = tx
                .query_row(
                    "SELECT amount FROM limits WHERE watch = ?1 AND token = ?2",
                    params![f.watch, f.token],
                    |r| r.get(0),
                )
                .optional()?;
            let enough = match (limit, places) {
                (Some(limit), Some(p)) if is_number => {
                    smallest(&limit, p as usize).map_or(true, |l| at_least(&f.amount, &l))
                }
                _ => true,
            };
            ("", enough)
        }
        _ => ("contract", true),
    };
    // Taken back before, and now it did happen: that is news again.
    tx.prepare_cached(
        "UPDATE events SET key = key || ':reversed:' || id WHERE key = ?1 AND state = 'reversed'",
    )?
    .execute(params![f.key])?;
    // Found again: it may be in another block now.
    tx.prepare_cached(
        "INSERT INTO events (key, watch, kind, token, symbol, amount, other, risk, block, tx,
                             seen, state, alert)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'new', ?12)
         ON CONFLICT (key) DO UPDATE SET block = excluded.block",
    )?
    .execute(params![
        f.key,
        f.watch,
        f.kind,
        f.token,
        symbol,
        amount,
        f.other,
        risk,
        f.block as i64,
        f.transaction,
        now()?,
        alert
    ])?;
    Ok(())
}

#[cfg(test)]
mod tests;

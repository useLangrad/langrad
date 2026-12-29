//! The side of a visitor, for the terminal: the page does the same itself.

use crate::{
    Ask, Card, Event, Key, Reply, Turn, messages_for,
    net::{Net, new_key, now, random},
    opened, read_link, read_listed, sealed, whole_list,
};
use anyhow::{Result, bail, ensure};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

/// Puts the parts of an answer in order.
#[derive(Default)]
pub struct Order {
    waiting: BTreeMap<u32, Reply>,
    next: u32,
}

impl Order {
    pub fn add(&mut self, r: Reply) -> Vec<Reply> {
        if r.part >= self.next && r.part < self.next + 10_000 {
            self.waiting.insert(r.part, r);
        }
        let mut out = Vec::new();
        while let Some(r) = self.waiting.remove(&self.next) {
            self.next += 1;
            out.push(r);
        }
        out
    }
}

pub struct Visit {
    net: Net,
    key: Key,
    to: String,
    turns: Vec<Turn>,
}

impl Visit {
    pub fn open(link: &str) -> Result<Self> {
        let (to, relays) = read_link(link)?;
        let key = new_key()?;
        let net = Net::open(&relays, &key.public(), |k, now| messages_for(k, now));
        net.wait_connected(Duration::from_secs(12))?;
        // The slower relays get a moment, too.
        std::thread::sleep(Duration::from_millis(400));
        Ok(Self {
            net,
            key,
            to,
            turns: Vec::new(),
        })
    }

    fn send(
        &mut self,
        question: Option<&str>,
        first: Duration,
        mut each: impl FnMut(Reply),
    ) -> Result<()> {
        let id: String = random::<16>()?.iter().map(|b| format!("{b:02x}")).collect();
        let ask = Ask {
            id: id.clone(),
            question: question.map(str::to_string),
            turns: self.turns.clone(),
        };
        ask.check()?;
        self.net
            .send(&sealed(&self.key, &self.to, &ask, now(), &random()?)?);
        let mut order = Order::default();
        let mut heard = Instant::now();
        let mut wait = first;
        loop {
            let left = wait.saturating_sub(heard.elapsed());
            if left.is_zero() {
                bail!("the worker does not answer; perhaps its computer is off");
            }
            let Some(e) = self.net.next(left) else {
                continue;
            };
            if e.pubkey != self.to {
                continue;
            }
            let Ok(r) = opened::<Reply>(&self.key, &e, now()) else {
                continue;
            };
            if r.id != id {
                continue;
            }
            heard = Instant::now();
            wait = Duration::from_secs(60);
            for r in order.add(r) {
                let done = r.done;
                each(r);
                if done {
                    return Ok(());
                }
            }
        }
    }

    /// Who is there
    pub fn card(&mut self) -> Result<Card> {
        let mut card = None;
        self.send(None, Duration::from_secs(12), |r| card = r.card)?;
        card.map_or_else(
            || bail!("the worker did not say who it is"),
            |c| Ok(c.cleaned()),
        )
    }

    /// Ask, and hear the answer piece by piece. Returns whether the model
    /// answered; otherwise the program said something.
    pub fn ask(&mut self, question: &str, mut piece: impl FnMut(&str)) -> Result<bool> {
        ensure!(!question.trim().is_empty(), "ask something");
        let (mut answer, mut note) = (String::new(), false);
        self.send(Some(question), Duration::from_secs(120), |r| {
            piece(&r.text);
            answer.push_str(&r.text);
            note |= r.note;
        })?;
        if !note {
            self.turns.push(Turn {
                question: question.to_string(),
                answer,
            });
            if self.turns.len() > 8 {
                self.turns.remove(0);
            }
        }
        Ok(!note)
    }
}

/// Everybody who stands in the public list now, by public key
pub fn list(relays: &[String], wait: Duration) -> Result<Vec<(String, Card)>> {
    let mut net = Net::open(relays, "", |_, now| whole_list(now));
    net.wait_connected(Duration::from_secs(12))?;
    let start = Instant::now();
    let mut newest: BTreeMap<String, Event> = BTreeMap::new();
    while start.elapsed() < wait {
        let Some(e) = net.next(wait.saturating_sub(start.elapsed())) else {
            break;
        };
        // A forged event must not push out a real one.
        let newer = newest
            .get(&e.pubkey)
            .is_none_or(|o| e.created_at > o.created_at);
        if newer && e.check().is_ok() && newest.len() < 1000 {
            newest.insert(e.pubkey.clone(), e);
        }
    }
    let read = |(k, e): (String, Event)| Some((k, read_listed(&e, now()).ok()??));
    Ok(newest.into_iter().filter_map(read).collect())
}

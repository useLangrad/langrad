//! Who is connected with whom.
//!
//! A computer waits at its address, which only the holder of its secret can
//! open. For a few minutes, while it shows a code, it also waits in a room with
//! a short name. Whether a browser is welcome is decided by the computer, in
//! the sealed messages; the relay only separates the connections.

use crate::limits::Limits;
use axum::body::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};

/// Why a connection ended or was refused
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    NoRoom,
    Away,
    Removed,
    TooSlow,
    Replaced,
    Wrong,
    TooMany,
    TooLarge,
    Origin,
    Silent,
    Stopping,
    Left,
}

impl Why {
    /// A short name for programs, and a sentence for people
    pub fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::NoRoom => (
                "no_room",
                "nobody waits there; check the code, or make a new one on the computer",
            ),
            Self::Away => (
                "away",
                "the computer is not connected; turn on remote access there",
            ),
            Self::Removed => ("removed", "the computer ended this connection"),
            Self::TooSlow => (
                "too_slow",
                "messages could not be delivered fast enough; connect again",
            ),
            Self::Replaced => ("replaced", "the same computer connected again"),
            Self::Wrong => ("wrong_message", "this message has the wrong form"),
            Self::TooMany => ("too_many", "too many connections or requests; try later"),
            Self::TooLarge => ("too_large", "this message is too large"),
            Self::Origin => ("origin", "this web page may not use this relay"),
            Self::Silent => ("silent", "nothing was heard for too long; connect again"),
            Self::Stopping => ("stopping", "the relay is restarting; connect again soon"),
            Self::Left => ("left", "the connection was closed"),
        }
    }

    /// For the end of a WebSocket
    pub fn code(self) -> u16 {
        match self {
            Self::Stopping => 1001,
            Self::Left => 1000,
            Self::NoRoom => 4001,
            Self::Away => 4002,
            Self::Removed => 4003,
            Self::TooSlow => 4004,
            Self::Replaced => 4005,
            Self::Wrong => 4006,
            Self::TooMany => 4007,
            Self::TooLarge => 4008,
            Self::Origin => 4009,
            Self::Silent => 4010,
        }
    }
}

/// The first message of every connection
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hello {
    /// From a computer. The address is made from it.
    Secret(String),
    /// From a paired browser
    Address(String),
    /// From a browser that was given a code: the first half of it
    Room(String),
}

/// What a computer may ask for
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// Also wait in this room, or in none. Browsers that came through an
    /// earlier room stay.
    Room(Option<String>),
    /// Disconnect one browser
    Drop(u32),
}

#[derive(Debug)]
pub enum Item {
    Text(String),
    Sealed(Bytes),
}

impl Item {
    fn len(&self) -> usize {
        match self {
            Self::Text(t) => t.len(),
            Self::Sealed(b) => b.len(),
        }
    }
}

/// A message that waits, counted until it is delivered or thrown away
#[derive(Debug)]
pub struct Waiting {
    pub item: Item,
    pub since: Instant,
    counts: [Arc<AtomicUsize>; 2],
    /// How many messages of the same browser wait
    turn: Option<Arc<AtomicUsize>>,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        for c in &self.counts {
            c.fetch_sub(self.item.len(), Relaxed);
        }
        if let Some(t) = &self.turn {
            t.fetch_sub(1, Relaxed);
        }
    }
}

/// The sending side of one connection
#[derive(Clone)]
pub struct Outbox {
    to: mpsc::Sender<Waiting>,
    bytes: Arc<AtomicUsize>,
    all: Arc<AtomicUsize>,
    end: Arc<watch::Sender<Option<Why>>>,
    most: usize,
    most_all: usize,
}

pub struct Inbox {
    pub from: mpsc::Receiver<Waiting>,
    pub end: watch::Receiver<Option<Why>>,
}

impl Outbox {
    pub fn new(limits: &Limits, all: &Arc<AtomicUsize>) -> (Self, Inbox) {
        let (to, from) = mpsc::channel(limits.waiting);
        let (end, ended) = watch::channel(None);
        let out = Self {
            to,
            bytes: Arc::default(),
            all: all.clone(),
            end: Arc::new(end),
            most: limits.waiting_bytes,
            most_all: limits.all_bytes,
        };
        (out, Inbox { from, end: ended })
    }

    /// False if there is no space for it.
    fn put(&self, item: Item) -> bool {
        self.put_from(item, None)
    }

    fn put_from(&self, item: Item, turn: Option<&Arc<AtomicUsize>>) -> bool {
        let counts = [self.bytes.clone(), self.all.clone()];
        let sizes = counts
            .each_ref()
            .map(|c| c.fetch_add(item.len(), Relaxed) + item.len());
        if let Some(t) = turn {
            t.fetch_add(1, Relaxed);
        }
        let waiting = Waiting {
            item,
            since: Instant::now(),
            counts,
            turn: turn.cloned(),
        };
        sizes[0] <= self.most && sizes[1] <= self.most_all && self.to.try_send(waiting).is_ok()
    }

    pub fn ended(&self) -> Option<Why> {
        *self.end.borrow()
    }

    /// The first reason stays.
    pub fn close(&self, why: Why) {
        self.end.send_if_modified(|e| {
            let first = e.is_none();
            if first {
                *e = Some(why);
            }
            first
        });
    }
}

struct Browser {
    from: IpAddr,
    out: Outbox,
    /// Its messages that the computer has not got yet
    pending: Arc<AtomicUsize>,
}

/// A connected computer and the browsers that reached it
struct Place {
    /// Tells a new connection of the same computer from the old one
    number: u64,
    computer: Outbox,
    browsers: HashMap<u32, Browser>,
    next: u32,
}

impl Place {
    fn remove(&mut self, channel: u32, why: Why) {
        if let Some(b) = self.browsers.remove(&channel) {
            b.out.close(why);
            self.tell(json!({"left": channel}));
        }
    }

    fn tell(&self, what: Value) {
        if !self.computer.put(Item::Text(what.to_string())) {
            // Without this message the computer would be wrong about who is there.
            self.computer.close(Why::TooSlow);
        }
    }
}

struct Room {
    address: String,
    until: Instant,
}

#[derive(Default)]
struct All {
    places: HashMap<String, Place>,
    rooms: HashMap<String, Room>,
}

#[derive(Default)]
pub struct Rooms {
    all: Mutex<All>,
    counter: AtomicU64,
    /// Bytes waiting for all receivers
    pub waiting: Arc<AtomicUsize>,
}

/// A connected computer. Dropping it ends the connections of its browsers.
pub struct Computer {
    rooms: Arc<Rooms>,
    address: String,
    number: u64,
}

/// A connected browser. Dropping it tells the computer.
pub struct Member {
    rooms: Arc<Rooms>,
    address: String,
    number: u64,
    channel: u32,
}

/// Where the computer with this secret is reached
pub fn address_of(secret: &str) -> String {
    let all = Sha256::digest(format!("langrad address\0{secret}"));
    all[..16].iter().map(|b| format!("{b:02x}")).collect()
}

fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_room(text: &str) -> bool {
    text.len() == 5
        && text
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

impl All {
    fn place(&mut self, address: &str, number: u64) -> Option<&mut Place> {
        let p = self.places.get_mut(address);
        p.filter(|p| p.number == number)
    }

    fn close_room(&mut self, address: &str) {
        self.rooms.retain(|_, r| r.address != address);
    }
}

impl Rooms {
    pub fn open(self: &Arc<Self>, secret: &str, out: Outbox) -> Result<Computer, Why> {
        if !is_hex(secret, 64) {
            return Err(Why::Wrong);
        }
        let address = address_of(secret);
        let number = self.counter.fetch_add(1, Relaxed);
        out.put(Item::Text(json!({ "ready": address }).to_string()));
        let place = Place {
            number,
            computer: out,
            browsers: HashMap::new(),
            next: 1,
        };
        let mut all = self.all.lock().unwrap();
        all.close_room(&address);
        if let Some(old) = all.places.insert(address.clone(), place) {
            old.computer.close(Why::Replaced);
            for b in old.browsers.values() {
                b.out.close(Why::Away);
            }
        }
        Ok(Computer {
            rooms: self.clone(),
            address,
            number,
        })
    }

    pub fn join(
        self: &Arc<Self>,
        limits: &Limits,
        hello: &Hello,
        from: IpAddr,
        out: Outbox,
    ) -> Result<Member, Why> {
        let mut all = self.all.lock().unwrap();
        let (address, room) = match hello {
            Hello::Secret(_) => return Err(Why::Wrong),
            Hello::Address(a) if is_hex(a, 32) => (a.clone(), None),
            Hello::Room(name) if is_room(name) => {
                let r = all.rooms.get(name).filter(|r| Instant::now() < r.until);
                (r.ok_or(Why::NoRoom)?.address.clone(), Some(name))
            }
            _ => return Err(Why::Wrong),
        };
        let p = all.places.get_mut(&address).ok_or(Why::Away)?;
        let same = p.browsers.values().filter(|b| b.from == from).count();
        // Nobody can take all places from one address.
        if p.browsers.len() >= limits.browsers || same * 2 >= limits.browsers {
            return Err(Why::TooMany);
        }
        let channel = p.next;
        p.next = p.next.checked_add(1).ok_or(Why::TooMany)?;
        out.put(Item::Text(json!({ "ready": true }).to_string()));
        p.tell(json!({"joined": channel, "room": room}));
        let pending = Arc::default();
        p.browsers.insert(channel, Browser { from, out, pending });
        Ok(Member {
            rooms: self.clone(),
            number: p.number,
            address,
            channel,
        })
    }

    /// Close rooms that ran out of time. Called every second.
    pub fn clean(&self) {
        let now = Instant::now();
        self.all.lock().unwrap().rooms.retain(|_, r| now < r.until);
    }

    pub fn close_all(&self) {
        let mut all = self.all.lock().unwrap();
        all.rooms.clear();
        for (_, p) in all.places.drain() {
            p.computer.close(Why::Stopping);
            for b in p.browsers.values() {
                b.out.close(Why::Stopping);
            }
        }
    }
}

impl Computer {
    pub fn order(&self, limits: &Limits, text: &str) -> Result<(), Why> {
        let order = serde_json::from_str(text).map_err(|_| Why::Wrong)?;
        let mut all = self.rooms.all.lock().unwrap();
        let all = &mut *all;
        let Some(place) = all.place(&self.address, self.number) else {
            return Ok(());
        };
        match order {
            Order::Drop(channel) => place.remove(channel, Why::Removed),
            Order::Room(room) => {
                if !room.as_deref().is_none_or(is_room) {
                    return Err(Why::Wrong);
                }
                all.close_room(&self.address);
                let Some(room) = room else { return Ok(()) };
                let taken = all.rooms.contains_key(&room);
                let answer = if taken { "room_taken" } else { "room" };
                if let Some(p) = all.place(&self.address, self.number) {
                    p.tell(json!({ answer: room }));
                }
                if !taken {
                    let address = self.address.clone();
                    let until = Instant::now() + limits.room;
                    all.rooms.insert(room, Room { address, until });
                }
            }
        }
        Ok(())
    }

    /// The first four bytes say for which browser the rest is. If that one is
    /// slow, the computer is read more slowly too, but not for long.
    pub async fn send(&self, limits: &Limits, mut message: Bytes) -> Result<(), Why> {
        if message.len() <= 4 {
            return Err(Why::Wrong);
        }
        let channel = message.split_to(4);
        let channel = u32::from_be_bytes(channel[..].try_into().expect("four bytes"));
        let end = Instant::now() + limits.patience;
        loop {
            {
                let mut all = self.rooms.all.lock().unwrap();
                let Some(p) = all.place(&self.address, self.number) else {
                    return Ok(());
                };
                // A browser that just left is no mistake of the computer.
                let Some(b) = p.browsers.get(&channel) else {
                    return Ok(());
                };
                if b.out.put(Item::Sealed(message.clone())) {
                    return Ok(());
                }
                if Instant::now() > end {
                    p.remove(channel, Why::TooSlow);
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        let mut all = self.rooms.all.lock().unwrap();
        if all.place(&self.address, self.number).is_none() {
            return;
        }
        all.close_room(&self.address);
        if let Some(p) = all.places.remove(&self.address) {
            for b in p.browsers.values() {
                b.out.close(Why::Away);
            }
        }
    }
}

impl Member {
    /// Waits while the computer is busy. Each browser has only a small part of
    /// the computer's queue, so one that sends a lot slows itself.
    pub async fn send(&self, limits: &Limits, message: &[u8]) -> Result<(), Why> {
        if message.is_empty() {
            return Err(Why::Wrong);
        }
        let whole = Bytes::from([&self.channel.to_be_bytes(), message].concat());
        let end = Instant::now() + limits.patience;
        loop {
            {
                let mut all = self.rooms.all.lock().unwrap();
                let p = all.place(&self.address, self.number).ok_or(Why::Away)?;
                let b = p.browsers.get(&self.channel).ok_or(Why::Removed)?;
                // The relay needs the last space to tell the computer who came
                // and left.
                let space = &p.computer.to;
                let full = space.capacity() * 4 <= space.max_capacity();
                if !full
                    && b.pending.load(Relaxed) < (limits.waiting / 8).max(1)
                    && p.computer
                        .put_from(Item::Sealed(whole.clone()), Some(&b.pending))
                {
                    return Ok(());
                }
                if Instant::now() > end {
                    p.remove(self.channel, Why::TooSlow);
                    return Err(Why::TooSlow);
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

impl Drop for Member {
    fn drop(&mut self) {
        let mut all = self.rooms.all.lock().unwrap();
        if let Some(p) = all.place(&self.address, self.number) {
            p.remove(self.channel, Why::Left);
        }
    }
}

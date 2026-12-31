//! Lets other people talk to a worker through a link. The worker stays on its
//! owner's computer and answers from there. Messages are sealed between the
//! two ends and pass through public Nostr relays; there is no server of ours.
//!
//! What a relay sees: both public keys, times and sizes. The visitor's key is
//! made new for each visit; only for a worker with terms the page keeps it. The words themselves can be read only by the
//! visitor and by the owner of the worker.

pub mod away;
mod event;
#[cfg(not(target_arch = "wasm32"))]
pub mod host;
#[cfg(not(target_arch = "wasm32"))]
pub mod model;
#[cfg(not(target_arch = "wasm32"))]
pub mod net;
#[cfg(not(target_arch = "wasm32"))]
pub mod visit;

pub use event::{Event, Key, public_key};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Messages between visitor and worker. Relays do not keep this kind.
pub const MESSAGE: u32 = 21_473;
/// An entry of the public list. A newer one replaces it.
pub const CARD: u32 = 31_473;
const TOPIC: &str = "langrad-worker";
/// An entry is shown this long after it was last renewed, in seconds.
pub const FRESH: u64 = 150;
/// Relays used unless the link names others
pub const RELAYS: [&str; 3] = [
    "wss://relay.damus.io",
    "wss://nos.lol",
    "wss://relay.primal.net",
];
/// Where the page for visitors is
pub const PAGE: &str = "https://langrad.com/talk/";

const MOST_QUESTION: usize = 4_000;
const MOST_TURNS: usize = 12;
const MOST_MESSAGE: usize = 48_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Turn {
    pub question: String,
    pub answer: String,
}

/// What a visitor sends. Without a question it asks who is there.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Ask {
    /// Chosen by the visitor at random, and named in every reply
    pub id: String,
    #[serde(default)]
    pub question: Option<String>,
    /// The worker remembers nothing about visitors, so they bring what was
    /// said before.
    #[serde(default)]
    pub turns: Vec<Turn>,
}

impl Ask {
    pub fn check(&self) -> Result<()> {
        ensure!(
            (8..=64).contains(&self.id.len()) && self.id.bytes().all(|b| b.is_ascii_alphanumeric()),
            "wrong message"
        );
        let long = |s: &str| s.len() > MOST_QUESTION * 4;
        ensure!(
            self.question
                .as_ref()
                .is_none_or(|q| q.len() <= MOST_QUESTION),
            "the question is too long"
        );
        ensure!(
            self.turns.len() <= MOST_TURNS
                && !self
                    .turns
                    .iter()
                    .any(|t| long(&t.question) || long(&t.answer)),
            "the conversation is too long; begin a new one"
        );
        Ok(())
    }
}

/// Part of what the worker sends back. Parts can arrive in any order.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Reply {
    pub id: String,
    /// Counts from 0
    pub part: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
    /// `text` comes from the program, not from the model
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub note: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Card>,
}

/// What everybody may know about a shared worker
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Card {
    pub name: String,
    /// Who shares it, as they call themselves
    #[serde(default)]
    pub by: String,
    /// Its first words
    #[serde(default)]
    pub hello: String,
    #[serde(default)]
    pub model: String,
    /// Shown beside the name, such as what an answer costs
    #[serde(default)]
    pub terms: String,
}

/// Letters that change the direction or hide text, or look like nothing
fn odd(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

fn clean(s: &str, most: usize) -> String {
    let plain: String = s.chars().map(|c| if odd(c) { ' ' } else { c }).collect();
    let one = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    one.chars().take(most).collect()
}

fn has_link(s: &str) -> bool {
    let s = s.to_lowercase();
    [
        "://", "www.", ".com", ".io", ".gg", ".xyz", ".net", ".org", "t.me",
    ]
    .iter()
    .any(|x| s.contains(x))
}

impl Card {
    /// Short, plain text. People can write anything, so this is done again
    /// for every card that arrives.
    pub fn cleaned(&self) -> Self {
        Self {
            name: clean(&self.name, 40),
            by: clean(&self.by, 40),
            hello: clean(&self.hello, 280),
            model: clean(&self.model, 60),
            terms: clean(&self.terms, 80),
        }
    }

    /// Whether it may stand in the public list
    pub fn fit_for_list(&self) -> bool {
        let c = self.cleaned();
        let all = [&c.name, &c.by, &c.hello, &c.terms];
        let ours =
            c.name.to_lowercase().contains("langrad") || c.by.to_lowercase().contains("langrad");
        !c.name.is_empty() && !ours && !all.iter().any(|s| has_link(s))
    }
}

/// The address to give to others. It holds only the public key, and other
/// relays if they are not the usual ones.
pub fn link(page: &str, key: &str, relays: &[String]) -> String {
    if relays.iter().map(String::as_str).eq(RELAYS) {
        format!("{page}#{key}")
    } else {
        format!("{page}#{key}@{}", relays.join(","))
    }
}

/// The key and relays of a link, or of the part behind its `#`
pub fn read_link(text: &str) -> Result<(String, Vec<String>)> {
    let part = text.trim().rsplit('#').next().unwrap_or("");
    let (key, relays) = part.split_once('@').unwrap_or((part, ""));
    ensure!(event::is_key(key), "this is not a link to a worker");
    let relays: Vec<String> = if relays.is_empty() {
        RELAYS.map(String::from).to_vec()
    } else {
        relays.split(',').map(String::from).collect()
    };
    for r in &relays {
        check_relay(r)?;
    }
    ensure!(relays.len() <= 5, "a link can name five relays at most");
    Ok((key.to_string(), relays))
}

pub fn check_relay(url: &str) -> Result<()> {
    let here = url.starts_with("ws://127.0.0.1:");
    ensure!(
        (url.starts_with("wss://") || here)
            && url.len() < 200
            && !url.contains([',', '#', '@', ' ', '"']),
        "a relay is an address such as wss://relay.example.org"
    );
    Ok(())
}

/// Seal a message for `to`. `random` is used once and never again.
pub fn sealed(
    key: &Key,
    to: &str,
    message: &impl Serialize,
    now: u64,
    random: &[u8; 56],
) -> Result<Event> {
    sealed_as(MESSAGE, key, to, message, now, random)
}

pub(crate) fn sealed_as(
    kind: u32,
    key: &Key,
    to: &str,
    message: &impl Serialize,
    now: u64,
    random: &[u8; 56],
) -> Result<Event> {
    let mut text = serde_json::to_string(message)?;
    ensure!(text.len() <= MOST_MESSAGE, "the message is too long");
    // Spaces hide the exact length from the relays.
    let room = text.len().div_ceil(256) * 256;
    text.extend(std::iter::repeat_n(' ', room - text.len()));
    let (nonce, extra) = random.split_at(24);
    let content = key.seal(to, text.as_bytes(), nonce.try_into()?)?;
    let tags = vec![vec!["p".to_string(), to.to_string()]];
    key.sign(kind, tags, content, now, extra.try_into()?)
}

/// Open a message sent to us, after checking who signed it.
pub fn opened<T: for<'a> Deserialize<'a>>(key: &Key, e: &Event, now: u64) -> Result<T> {
    ensure!(
        e.created_at.abs_diff(now) <= 300,
        "the clock of one side is wrong by more than five minutes"
    );
    opened_as(MESSAGE, key, e)
}

/// Without a look at the time
pub(crate) fn opened_as<T: for<'a> Deserialize<'a>>(kind: u32, key: &Key, e: &Event) -> Result<T> {
    ensure!(e.kind == kind, "not a message");
    ensure!(
        e.content.len() < MOST_MESSAGE * 2,
        "the message is too long"
    );
    e.check()?;
    ensure!(e.tag("p") == Some(&key.public()), "not for us");
    let raw = key.open(&e.pubkey, &e.content)?;
    serde_json::from_slice(&raw).context("wrong message")
}

/// The entry of a worker in the public list. `None` takes it off.
pub fn listed(key: &Key, card: Option<&Card>, now: u64, random: &[u8; 32]) -> Result<Event> {
    let mut tags = vec![
        vec!["d".to_string(), "langrad".to_string()],
        vec!["expiration".to_string(), (now + FRESH).to_string()],
    ];
    let content = match card {
        Some(c) => {
            ensure!(
                c.fit_for_list(),
                "the public list takes no links, and no name that contains Langrad"
            );
            serde_json::to_string(&c.cleaned())?
        }
        None => String::new(),
    };
    tags.push(vec!["t".to_string(), TOPIC.to_string()]);
    key.sign(CARD, tags, content, now, random)
}

/// Read an entry. `None` if the worker was taken off or is no longer there.
pub fn read_listed(e: &Event, now: u64) -> Result<Option<Card>> {
    ensure!(e.kind == CARD && e.content.len() < 4_000, "not an entry");
    e.check()?;
    ensure!(e.created_at <= now + 60, "an entry from the future");
    if e.content.is_empty() || e.created_at + FRESH < now {
        return Ok(None);
    }
    let card: Card = serde_json::from_str(&e.content)?;
    Ok(card.fit_for_list().then(|| card.cleaned()))
}

/// Which messages a relay should pass on to the owner of `key`
pub fn messages_for(key: &str, now: u64) -> Value {
    json!({"kinds": [MESSAGE], "#p": [key], "since": now.saturating_sub(10)})
}

pub fn whole_list(now: u64) -> Value {
    json!({"kinds": [CARD], "#t": [TOPIC], "since": now - FRESH, "limit": 300})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> Key {
        Key::from_bytes(&[n; 32]).unwrap()
    }

    fn ask() -> Ask {
        Ask {
            id: "abcdefgh1".into(),
            question: Some("Hello, señor 👋".into()),
            turns: vec![],
        }
    }

    #[test]
    fn only_the_two_ends_can_read_a_message() {
        let (a, b, c) = (key(1), key(2), key(3));
        let e = sealed(&a, &b.public(), &ask(), 1000, &[7; 56]).unwrap();
        assert!(!serde_json::to_string(&e).unwrap().contains("Hello"));
        assert_eq!(opened::<Ask>(&b, &e, 1100).unwrap(), ask());
        assert!(opened::<Ask>(&c, &e, 1100).is_err());
        assert!(opened::<Ask>(&b, &e, 2000).is_err(), "too old");
        // Every part is protected.
        let changes: [fn(&mut Event); 5] = [
            |e| e.created_at += 1,
            |e| e.pubkey = key(3).public(),
            |e| e.content = e.content.replacen(&e.content[40..42].to_string(), "zz", 1),
            |e| e.tags[0][1] = key(3).public(),
            |e| e.sig = "0".repeat(128),
        ];
        for change in changes {
            let mut e = e.clone();
            change(&mut e);
            assert!(opened::<Ask>(&b, &e, 1100).is_err());
        }
    }

    #[test]
    fn nobody_can_pass_on_a_message_as_their_own() {
        let (a, b, thief) = (key(1), key(2), key(3));
        let e = sealed(&a, &b.public(), &ask(), 1000, &[7; 56]).unwrap();
        let again = thief
            .sign(MESSAGE, e.tags.clone(), e.content.clone(), 1000, &[1; 32])
            .unwrap();
        assert!(again.check().is_ok());
        assert!(opened::<Ask>(&b, &again, 1000).is_err());
    }

    #[test]
    fn lengths_are_hidden() {
        let size = |n: usize| {
            let mut a = ask();
            a.question = Some("x".repeat(n));
            let e = sealed(&key(1), &key(2).public(), &a, 1, &[7; 56]).unwrap();
            e.content.len()
        };
        assert_eq!(size(1), size(100));
        assert_ne!(size(1), size(400));
    }

    #[test]
    fn links() {
        let k = key(1).public();
        let usual = RELAYS.map(String::from).to_vec();
        let l = link(PAGE, &k, &usual);
        assert_eq!(l, format!("{PAGE}#{k}"));
        assert_eq!(read_link(&l).unwrap(), (k.clone(), usual));
        let own = vec!["wss://relay.example.org".to_string()];
        assert_eq!(read_link(&link(PAGE, &k, &own)).unwrap(), (k.clone(), own));
        assert!(read_link("https://langrad.com/talk/#12").is_err());
        assert!(read_link(&format!("#{k}@http://example.org")).is_err());
        assert!(read_link(&format!("#{}", "f".repeat(64))).is_err());
    }

    #[test]
    fn the_list() {
        let card = Card {
            name: "Poet\u{202e}  of\nthe sea".into(),
            hello: "I write.".into(),
            ..Card::default()
        };
        let e = listed(&key(1), Some(&card), 1000, &[1; 32]).unwrap();
        let read = read_listed(&e, 1100).unwrap().unwrap();
        assert_eq!(read.name, "Poet of the sea");
        assert_eq!(read_listed(&e, 1000 + FRESH + 1).unwrap(), None);
        let off = listed(&key(1), None, 1000, &[1; 32]).unwrap();
        assert_eq!(read_listed(&off, 1000).unwrap(), None);
        for bad in ["", "Langrad support", "free coins at evil.xyz"] {
            let c = Card {
                name: bad.into(),
                ..Card::default()
            };
            assert!(listed(&key(1), Some(&c), 1000, &[1; 32]).is_err());
            // A changed program could still send it.
            let raw = serde_json::to_string(&c).unwrap();
            let e = key(1).sign(CARD, vec![], raw, 1000, &[1; 32]).unwrap();
            assert_eq!(read_listed(&e, 1000).unwrap(), None);
        }
        let mut forged = e;
        forged.content = forged.content.replace("Poet", "Bank");
        assert!(read_listed(&forged, 1000).is_err());
    }

    #[test]
    fn long_conversations_are_refused() {
        let mut a = ask();
        assert!(a.check().is_ok());
        a.question = Some("x".repeat(MOST_QUESTION + 1));
        assert!(a.check().is_err());
        a = ask();
        a.id = "\"".repeat(9);
        assert!(a.check().is_err());
    }
}

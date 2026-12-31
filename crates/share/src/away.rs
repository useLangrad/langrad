//! While the computer of a worker is off. Its owner can let visitors leave a
//! question at the away desk, a small server of Langrad (apps/answers). The
//! question is sealed for the worker as every message is, so the desk keeps
//! it without being able to read it, for a day at most. When the computer is
//! back, the worker itself answers, and the answer waits at the desk in the
//! same way, sealed for the visitor.
//!
//! The desk sees what a relay sees: both public keys, times and sizes. Unlike
//! a visit, the visitor's key stays the same until the answer was read.

use crate::{Card, Event, Key, opened_as, sealed_as};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

/// Who the worker is, signed by itself. A newer one replaces it.
pub const AWAY_CARD: u32 = 31_474;
/// A sealed question or answer that waits at the desk
pub const LEFT: u32 = 21_474;
/// The receiver read these, and the desk erases them
pub const DONE: u32 = 21_475;
/// The desk keeps a message this long, in seconds.
pub const KEPT: u64 = 86_400;
/// The desk refuses a writer whose clock is further off.
const CLOCK: u64 = 600;
/// Where the desk is
pub const DESK: &str = "https://langrad.com/api/away";

fn to_self(key: &Key) -> Vec<Vec<String>> {
    vec![vec!["p".to_string(), key.public()]]
}

/// The card to leave at the desk: it says that questions are taken while the
/// computer is off. `None` takes the worker off the desk, with all that waits.
pub fn away_card(key: &Key, card: Option<&Card>, now: u64, random: &[u8; 32]) -> Result<Event> {
    let content = match card {
        Some(c) => serde_json::to_string(&c.cleaned())?,
        None => String::new(),
    };
    key.sign(AWAY_CARD, to_self(key), content, now, random)
}

/// The card of `worker` as the desk gave it. The desk cannot forge one.
pub fn read_away_card(e: &Event, worker: &str) -> Result<Card> {
    ensure!(
        e.kind == AWAY_CARD && e.pubkey == worker && !e.content.is_empty(),
        "not the card of this worker"
    );
    ensure!(e.content.len() < 4_000, "not a card");
    e.check()?;
    let card: Card = serde_json::from_str(&e.content)?;
    Ok(card.cleaned())
}

/// Seal a question or an answer to leave at the desk.
pub fn left(
    key: &Key,
    to: &str,
    message: &impl Serialize,
    now: u64,
    random: &[u8; 56],
) -> Result<Event> {
    sealed_as(LEFT, key, to, message, now, random)
}

/// Open what was left for us, if it is not older than the desk keeps it.
pub fn read_left<T: for<'a> Deserialize<'a>>(key: &Key, e: &Event, now: u64) -> Result<T> {
    ensure!(
        e.created_at <= now + CLOCK && now <= e.created_at + KEPT + CLOCK,
        "this message is too old"
    );
    opened_as(LEFT, key, e)
}

/// Tell the desk to erase messages that were left for us and are read.
pub fn done(key: &Key, ids: &[String], now: u64, random: &[u8; 32]) -> Result<Event> {
    ensure!(ids.len() <= 100, "too many at once");
    key.sign(DONE, to_self(key), serde_json::to_string(ids)?, now, random)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ask, MESSAGE, opened, sealed};

    fn key(n: u8) -> Key {
        Key::from_bytes(&[n; 32]).unwrap()
    }

    fn ask() -> Ask {
        Ask {
            id: "abcdefgh1".into(),
            question: Some("Are you there?".into()),
            turns: vec![],
        }
    }

    #[test]
    fn a_left_question_opens_for_a_day_and_only_for_the_worker() {
        let (worker, visitor, other) = (key(1), key(2), key(3));
        let e = left(&visitor, &worker.public(), &ask(), 1000, &[7; 56]).unwrap();
        assert_eq!(e.kind, LEFT);
        assert!(!e.content.contains("there"));
        for later in [1000, 1000 + KEPT, 1000 + KEPT + CLOCK] {
            assert_eq!(read_left::<Ask>(&worker, &e, later).unwrap(), ask());
        }
        assert!(read_left::<Ask>(&worker, &e, 1000 + KEPT + CLOCK + 1).is_err());
        assert!(read_left::<Ask>(&worker, &e, 1000 - CLOCK - 1).is_err());
        assert!(read_left::<Ask>(&other, &e, 1000).is_err());
        // Changed on the way
        let mut changed = e.clone();
        changed.created_at += 1;
        assert!(read_left::<Ask>(&worker, &changed, 1000).is_err());
    }

    #[test]
    fn a_left_message_and_a_live_one_cannot_stand_in_for_each_other() {
        let (worker, visitor) = (key(1), key(2));
        let later = left(&visitor, &worker.public(), &ask(), 1000, &[7; 56]).unwrap();
        assert!(opened::<Ask>(&worker, &later, 1000).is_err());
        let live = sealed(&visitor, &worker.public(), &ask(), 1000, &[7; 56]).unwrap();
        assert_eq!(live.kind, MESSAGE);
        assert!(read_left::<Ask>(&worker, &live, 1000).is_err());
        // Nor with the kind changed: the signature covers it.
        let mut forged = live.clone();
        forged.kind = LEFT;
        assert!(read_left::<Ask>(&worker, &forged, 1000).is_err());
    }

    #[test]
    fn only_the_worker_can_write_its_card() {
        let (worker, other) = (key(1), key(2));
        let card = Card {
            name: "Rust\u{202e} helper".into(),
            hello: "Ask me.".into(),
            ..Card::default()
        };
        let e = away_card(&worker, Some(&card), 1000, &[4; 32]).unwrap();
        let read = read_away_card(&e, &worker.public()).unwrap();
        assert_eq!(read.name, "Rust helper", "cleaned again on reading");
        assert!(read_away_card(&e, &other.public()).is_err());
        let forged = away_card(&other, Some(&card), 1000, &[4; 32]).unwrap();
        assert!(read_away_card(&forged, &worker.public()).is_err());
        let mut changed = e.clone();
        changed.content = changed.content.replace("Ask me.", "Send money");
        assert!(read_away_card(&changed, &worker.public()).is_err());
        let off = away_card(&worker, None, 1001, &[4; 32]).unwrap();
        assert!(off.content.is_empty());
        assert!(read_away_card(&off, &worker.public()).is_err());
    }

    #[test]
    fn done_names_what_was_read() {
        let worker = key(1);
        let e = done(&worker, &["ab".repeat(32)], 1000, &[4; 32]).unwrap();
        assert_eq!(e.kind, DONE);
        assert_eq!(e.tag("p"), Some(&worker.public()));
        e.check().unwrap();
        assert!(done(&worker, &vec![String::new(); 101], 1000, &[4; 32]).is_err());
    }
}

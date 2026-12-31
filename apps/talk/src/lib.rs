//! Talking to a shared worker from a web page. The page keeps the connections
//! and shows the words; sealing, opening and checking happen here, with the
//! same code as on the other side.
//!
//! The page asks for room, fills it with one request as JSON, and calls `run`.

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use share::{
    Ask, Event, Key, PAGE, Reply, Turn,
    away::{done, left, read_away_card, read_left},
    link, messages_for, opened, read_link, read_listed, sealed, whole_list,
};
use std::cell::RefCell;

/// Random numbers come from the browser, written in hexadecimal.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum Request {
    /// Prepare a visit to the worker of a link
    Visit { link: String, random: String },
    Ask {
        id: String,
        question: Option<String>,
        turns: Vec<Turn>,
        now: u64,
        random: String,
    },
    /// Open an answer
    Read { event: Event, now: u64 },
    /// What to ask relays for to see the public list
    List { now: u64 },
    /// Check one entry of the list
    Entry { event: Event, now: u64 },
    /// Check the card that the worker left at the away desk
    Away { event: Event },
    /// Seal a question to leave at the desk while the worker is away
    Leave {
        id: String,
        question: String,
        turns: Vec<Turn>,
        now: u64,
        random: String,
    },
    /// Open an answer that the worker left at the desk
    Later { event: Event, now: u64 },
    /// Tell the desk to erase answers that were read
    Done {
        ids: Vec<String>,
        now: u64,
        random: String,
    },
}

struct Visit {
    key: Key,
    to: String,
}

#[derive(Default)]
struct State {
    given: Vec<u8>,
    visit: Option<Visit>,
    text: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn bytes<const N: usize>(hex: &str) -> Result<[u8; N]> {
    let raw: Option<Vec<u8>> = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok())
        .collect();
    raw.and_then(|r| r.try_into().ok())
        .context("wrong random numbers")
}

impl State {
    fn run(&mut self) -> Result<Value> {
        let raw = std::mem::take(&mut self.given);
        Ok(match serde_json::from_slice(&raw)? {
            Request::Visit { link, random } => {
                let (to, relays) = read_link(&link)?;
                let key = Key::from_bytes(&bytes(&random)?)?;
                let me = key.public();
                let worker = to.clone();
                self.visit = Some(Visit { key, to });
                json!({"me": me, "to": worker, "relays": relays})
            }
            Request::Ask {
                id,
                question,
                turns,
                now,
                random,
            } => {
                let v = self.visit()?;
                let ask = Ask {
                    id,
                    question,
                    turns,
                };
                ask.check()?;
                let event = sealed(&v.key, &v.to, &ask, now, &bytes(&random)?)?;
                json!({"event": event, "listen": messages_for(&v.key.public(), now)})
            }
            Request::Read { event, now } => {
                let v = self.visit()?;
                if event.pubkey != v.to {
                    return Ok(Value::Null);
                }
                let mut reply: Reply = opened(&v.key, &event, now)?;
                reply.card = reply.card.map(|c| c.cleaned());
                json!(reply)
            }
            Request::Away { event } => json!(read_away_card(&event, &self.visit()?.to)?),
            Request::Leave {
                id,
                question,
                turns,
                now,
                random,
            } => {
                let v = self.visit()?;
                let ask = Ask {
                    id,
                    question: Some(question),
                    turns,
                };
                ask.check()?;
                json!({"event": left(&v.key, &v.to, &ask, now, &bytes(&random)?)?})
            }
            Request::Later { event, now } => {
                let v = self.visit()?;
                if event.pubkey != v.to {
                    return Ok(Value::Null);
                }
                let mut reply: Reply = read_left(&v.key, &event, now)?;
                reply.card = None;
                json!(reply)
            }
            Request::Done { ids, now, random } => {
                json!({"event": done(&self.visit()?.key, &ids, now, &bytes(&random)?)?})
            }
            Request::List { now } => json!({
                "relays": share::RELAYS,
                "listen": whole_list(now),
            }),
            Request::Entry { event, now } => {
                let relays = share::RELAYS.map(String::from);
                let card = read_listed(&event, now)?;
                json!({"key": event.pubkey, "at": event.created_at, "card": card,
                       "link": link(PAGE, &event.pubkey, &relays)})
            }
        })
    }

    fn visit(&self) -> Result<&Visit> {
        self.visit.as_ref().context("no link was opened")
    }
}

/// Room for one request of `size` bytes
#[unsafe(no_mangle)]
pub extern "C" fn room(size: usize) -> *mut u8 {
    STATE.with_borrow_mut(|s| {
        s.given = vec![0; size];
        s.given.as_mut_ptr()
    })
}

/// 0 if it worked and the text holds the answer; otherwise it says why not.
#[unsafe(no_mangle)]
pub extern "C" fn run() -> i32 {
    STATE.with_borrow_mut(|s| {
        let answer = s.run();
        let failed = answer.is_err();
        s.text = answer.map_or_else(|e| format!("{e:#}"), |v| v.to_string());
        i32::from(failed)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn text_at() -> *const u8 {
    STATE.with_borrow(|s| s.text.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn text_size() -> usize {
    STATE.with_borrow(|s| s.text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(s: &mut State, v: Value) -> Result<Value> {
        s.given = v.to_string().into_bytes();
        s.run()
    }

    #[test]
    fn a_visit_from_the_page() {
        let owner = Key::from_bytes(&[9; 32]).unwrap();
        let mut s = State::default();
        let link = format!("https://langrad.com/talk/#{}", owner.public());
        let hello = ask(
            &mut s,
            json!({"do": "visit", "link": link, "random": "07".repeat(32)}),
        )
        .unwrap();
        assert_eq!(hello["relays"].as_array().unwrap().len(), 3);
        let sent = ask(
            &mut s,
            json!({"do": "ask", "id": "abcdefgh", "question": "Hi", "turns": [],
                   "now": 1000, "random": "01".repeat(56)}),
        )
        .unwrap();
        let event: Event = serde_json::from_value(sent["event"].clone()).unwrap();
        let heard: Ask = opened(&owner, &event, 1000).unwrap();
        assert_eq!(heard.question.as_deref(), Some("Hi"));

        let reply = Reply {
            id: heard.id,
            text: "Hello".into(),
            done: true,
            ..Reply::default()
        };
        let back = sealed(&owner, &event.pubkey, &reply, 1001, &[3; 56]).unwrap();
        let read = ask(&mut s, json!({"do": "read", "event": back, "now": 1001})).unwrap();
        assert_eq!(read["text"], "Hello");

        // Somebody else may send to us, but is not heard.
        let other = Key::from_bytes(&[8; 32]).unwrap();
        let false_one = sealed(&other, &event.pubkey, &reply, 1001, &[3; 56]).unwrap();
        let read = ask(
            &mut s,
            json!({"do": "read", "event": false_one, "now": 1001}),
        );
        assert_eq!(read.unwrap(), Value::Null);
    }

    #[test]
    fn a_question_left_from_the_page_and_its_answer() {
        use share::{
            Card,
            away::{DONE, away_card},
        };
        let owner = Key::from_bytes(&[9; 32]).unwrap();
        let mut s = State::default();
        let link = format!("https://langrad.com/talk/#{}", owner.public());
        let hello = ask(
            &mut s,
            json!({"do": "visit", "link": link, "random": "07".repeat(32)}),
        )
        .unwrap();
        assert_eq!(hello["to"], owner.public());

        // The card at the desk is believed only if the worker signed it.
        let card = Card {
            name: "Rust helper".into(),
            ..Card::default()
        };
        let real = away_card(&owner, Some(&card), 1000, &[2; 32]).unwrap();
        let read = ask(&mut s, json!({"do": "away", "event": real})).unwrap();
        assert_eq!(read["name"], "Rust helper");
        let other = Key::from_bytes(&[8; 32]).unwrap();
        let forged = away_card(&other, Some(&card), 1000, &[2; 32]).unwrap();
        assert!(ask(&mut s, json!({"do": "away", "event": forged})).is_err());

        let sent = ask(
            &mut s,
            json!({"do": "leave", "id": "abcdefgh", "question": "Still there?", "turns": [],
                   "now": 1000, "random": "01".repeat(56)}),
        )
        .unwrap();
        let event: Event = serde_json::from_value(sent["event"].clone()).unwrap();
        // Half a day later the worker is back.
        let heard: Ask = read_left(&owner, &event, 44_000).unwrap();
        assert_eq!(heard.question.as_deref(), Some("Still there?"));
        let reply = Reply {
            id: heard.id,
            text: "Now I am".into(),
            done: true,
            ..Reply::default()
        };
        let back = left(&owner, &event.pubkey, &reply, 44_000, &[3; 56]).unwrap();
        let read = ask(&mut s, json!({"do": "later", "event": back, "now": 50_000})).unwrap();
        assert_eq!(
            (read["id"].as_str(), read["text"].as_str()),
            (Some("abcdefgh"), Some("Now I am"))
        );
        // Somebody else cannot answer in its place, and a day ends.
        let false_one = left(&other, &event.pubkey, &reply, 44_000, &[3; 56]).unwrap();
        let read = ask(
            &mut s,
            json!({"do": "later", "event": false_one, "now": 50_000}),
        );
        assert_eq!(read.unwrap(), Value::Null);
        assert!(
            ask(
                &mut s,
                json!({"do": "later", "event": back, "now": 44_000 + 90_000})
            )
            .is_err()
        );

        let erase = ask(
            &mut s,
            json!({"do": "done", "ids": [back.id], "now": 50_000, "random": "05".repeat(32)}),
        )
        .unwrap();
        let erase: Event = serde_json::from_value(erase["event"].clone()).unwrap();
        assert_eq!((erase.kind, &erase.pubkey), (DONE, &event.pubkey));
        erase.check().unwrap();
    }

    #[test]
    fn wrong_requests_are_errors() {
        let mut s = State::default();
        for wrong in [
            json!({"do": "ask", "id": "abcdefgh", "turns": [], "now": 1, "random": ""}),
            json!({"do": "visit", "link": "https://langrad.com/talk/", "random": "07".repeat(32)}),
            json!({"do": "nothing"}),
        ] {
            assert!(ask(&mut s, wrong).is_err());
        }
    }
}

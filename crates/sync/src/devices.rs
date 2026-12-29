//! The computer's list of paired devices, waiting questions and the code.
//!
//! All of it is in one file, so the window and the connections, in any thread
//! or process, always act on the same state, also after a restart.

use crate::{HALF, LETTERS, Need, Refusal, Scope, address_of, hex, random, unhex};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{
    Connection, OptionalExtension, Row, Transaction, TransactionBehavior, named_params, params,
};
use serde::Serialize;
use std::path::Path;

/// How long a code and a question are good for.
const CODE: i64 = 5 * 60;
/// Wrong tries before a code ends.
const TRIES: i64 = 5;
/// Wrong tries in an hour, over all codes.
const HOURLY: i64 = 20;
const QUESTIONS: i64 = 3;
const DEVICES: i64 = 20;
/// A device that was not used this long must be paired again.
const UNUSED: i64 = 30 * 24 * 3600;
pub const SESSION: i64 = 12 * 3600;
/// The record keeps this many of the newest entries.
const RECORD: i64 = 10_000;
/// Clocks are corrected a little now and then, also backwards.
const CLOCK: i64 = 5 * 60;

/// Whether something that began and ends is good now. A clock that was set
/// back must not make old things good again.
pub fn live(began: i64, ends: i64, now: i64) -> bool {
    began - CLOCK <= now && now < ends
}

#[derive(Debug, Serialize, PartialEq, Clone)]
pub struct Code {
    pub code: String,
    /// Where to wait for the browser. Only this part may be told to the relay.
    pub room: String,
    pub expires: i64,
}

/// A browser that knew the code and waits for a yes.
#[derive(Debug, Serialize, PartialEq, Clone)]
pub struct Asking {
    pub id: String,
    /// What the browser calls itself; it can say anything
    pub name: String,
    pub asked: i64,
    pub expires: i64,
    /// The browser must show the same
    pub number: String,
}

#[derive(Debug, Serialize, PartialEq, Clone)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub scope: Scope,
    pub added: i64,
    pub seen: Option<i64>,
    pub expires: i64,
    pub expired: bool,
}

/// One entry of the record. It says what kind of thing happened, not with what.
#[derive(Debug, Serialize, PartialEq, Clone)]
pub struct Event {
    pub time: i64,
    pub device: Option<String>,
    pub name: Option<String>,
    pub what: String,
    pub result: String,
}

pub struct Address {
    pub address: String,
    /// Only for the relay, to show that this computer may wait there
    pub secret: String,
}

pub enum Answer {
    Waiting,
    Yes(Device),
    No,
}

pub struct Devices(Connection);

/// Names come from outside and are shown to the user: one line, no invisible
/// characters that hide or turn around text.
fn clean(name: &str) -> String {
    let ok = |c: &char| {
        !matches!(*c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
    };
    let name: String = name
        .chars()
        .take(200)
        .filter(ok)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    name.chars()
        .take(60)
        .collect::<String>()
        .trim_end()
        .to_string()
}

fn scope(word: &str) -> Scope {
    // A word from a newer version gives no more than looking.
    if word == "work" {
        Scope::Work
    } else {
        Scope::Look
    }
}

fn word(s: Scope) -> &'static str {
    match s {
        Scope::Look => "look",
        Scope::Work => "work",
    }
}

const FIELDS: &str = "id, name, scope, added, seen, used, expires";

fn device(r: &Row, now: i64) -> rusqlite::Result<Device> {
    let expires = r.get(6)?;
    Ok(Device {
        id: r.get(0)?,
        name: r.get(1)?,
        scope: scope(&r.get::<_, String>(2)?),
        added: r.get(3)?,
        seen: r.get(4)?,
        expires,
        expired: !live(r.get(5)?, expires, now),
    })
}

fn note(db: &Connection, now: i64, device: Option<&str>, what: &str, result: &str) -> Result<()> {
    db.execute(
        "INSERT INTO events (time, device, what, result) VALUES (?1, ?2, ?3, ?4)",
        params![now, device, what, result],
    )?;
    db.execute(
        "DELETE FROM events WHERE id <= (SELECT max(id) FROM events) - ?1",
        [RECORD],
    )?;
    Ok(())
}

/// Like [`note`], but one entry a minute for what a device can repeat at will,
/// so that it cannot push everything else out of the record.
fn note_seldom(db: &Connection, now: i64, id: &str, what: &str, result: &str) -> Result<()> {
    let last: Option<i64> = db.query_row(
        "SELECT max(time) FROM events WHERE device = ?1 AND what = ?2 AND result = ?3",
        params![id, what, result],
        |r| r.get(0),
    )?;
    if last.is_none_or(|t| !(t..t + 60).contains(&now)) {
        note(db, now, Some(id), what, result)?;
    }
    Ok(())
}

impl Devices {
    pub fn open(home: &Path) -> Result<Self> {
        let db = learn::open_private(
            &home.join("devices.db"),
            &["CREATE TABLE computer (
                   one INTEGER PRIMARY KEY CHECK (one = 1),
                   key TEXT NOT NULL,
                   secret TEXT NOT NULL
               );
               CREATE TABLE code (
                   one INTEGER PRIMARY KEY CHECK (one = 1),
                   room TEXT NOT NULL,
                   secret TEXT NOT NULL,
                   tries INTEGER NOT NULL,
                   made INTEGER NOT NULL,
                   expires INTEGER NOT NULL
               );
               CREATE TABLE wrong (time INTEGER NOT NULL);
               CREATE TABLE devices (
                   id TEXT PRIMARY KEY,
                   key TEXT NOT NULL UNIQUE,
                   name TEXT NOT NULL,
                   scope TEXT NOT NULL,
                   added INTEGER NOT NULL,
                   seen INTEGER,
                   used INTEGER NOT NULL,
                   expires INTEGER NOT NULL,
                   revoked INTEGER
               );
               CREATE TABLE questions (
                   id TEXT PRIMARY KEY,
                   key TEXT NOT NULL UNIQUE,
                   name TEXT NOT NULL,
                   number TEXT NOT NULL,
                   asked INTEGER NOT NULL,
                   expires INTEGER NOT NULL,
                   device TEXT REFERENCES devices (id)
               );
               CREATE TABLE events (
                   id INTEGER PRIMARY KEY AUTOINCREMENT,
                   time INTEGER NOT NULL,
                   device TEXT REFERENCES devices (id),
                   what TEXT NOT NULL,
                   result TEXT NOT NULL
               );
               CREATE INDEX events_of ON events (device, what, result, time);"],
        )?;
        let known: i64 = db.query_row("SELECT count(*) FROM computer", [], |r| r.get(0))?;
        if known == 0 {
            let key = snow::Builder::new(crate::PAIR.parse()?).generate_keypair()?;
            // Whoever is first at the same moment decides the key.
            db.execute(
                "INSERT OR IGNORE INTO computer (one, key, secret) VALUES (1, ?1, ?2)",
                [hex(&key.private), hex(&random::<32>()?)],
            )?;
        }
        Ok(Self(db))
    }

    #[cfg(test)]
    pub(crate) fn set_code(&self, room: &str, secret: &str) {
        let n = self
            .0
            .execute("UPDATE code SET room = ?1, secret = ?2", [room, secret]);
        assert_eq!(n.unwrap(), 1);
    }

    fn change(&self) -> Result<Transaction<'_>> {
        Ok(Transaction::new_unchecked(
            &self.0,
            TransactionBehavior::Immediate,
        )?)
    }

    pub(crate) fn key(&self) -> Result<[u8; 32]> {
        let key: String = self
            .0
            .query_row("SELECT key FROM computer", [], |r| r.get(0))?;
        unhex(&key)
    }

    /// Where paired browsers reach this computer.
    pub fn address(&self) -> Result<Address> {
        let secret: String = self
            .0
            .query_row("SELECT secret FROM computer", [], |r| r.get(0))?;
        Ok(Address {
            address: address_of(&secret),
            secret,
        })
    }

    /// Make a code. An earlier one stops working.
    pub fn start_code(&self, now: i64) -> Result<Code> {
        let tx = self.change()?;
        tx.execute("DELETE FROM wrong WHERE time <= ?1 - 3600", [now])?;
        ensure!(
            wrong(&tx, now)? < HOURLY,
            "too many wrong codes were tried; wait an hour before pairing"
        );
        let letters: String = random::<{ 2 * HALF }>()?
            .iter()
            .map(|b| LETTERS[*b as usize % LETTERS.len()] as char)
            .collect();
        let (room, secret) = letters.split_at(HALF);
        tx.execute(
            "INSERT OR REPLACE INTO code (one, room, secret, tries, made, expires)
             VALUES (1, ?1, ?2, ?3, ?4, ?5)",
            params![room, secret, TRIES, now, now + CODE],
        )?;
        note(&tx, now, None, "make code", "done")?;
        tx.commit()?;
        self.code(now)?.context("the code could not be saved")
    }

    /// The code that works now, if there is one.
    pub fn code(&self, now: i64) -> Result<Option<Code>> {
        let row = self
            .0
            .query_row("SELECT room, secret, made, expires FROM code", [], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                ))
            })
            .optional()?;
        Ok(row
            .filter(|(_, _, made, expires)| live(*made, *expires, now))
            .map(|(room, secret, _, expires)| Code {
                code: format!("{room}-{secret}"),
                room,
                expires,
            }))
    }

    pub fn cancel_code(&self) -> Result<()> {
        self.0.execute("DELETE FROM code", [])?;
        Ok(())
    }

    /// Use the code up for one question. Gives the question's id, or nothing
    /// if the code is wrong, used or too old.
    pub(crate) fn ask(
        &self,
        room: &str,
        secret: &str,
        key: &str,
        name: &str,
        number: &str,
        now: i64,
    ) -> Result<Option<String>> {
        let tx = self.change()?;
        let code = tx
            .query_row("SELECT room, secret, made, expires FROM code", [], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                ))
            })
            .optional()?;
        let Some((_, right, ..)) =
            code.filter(|(r, _, made, expires)| r == room && live(*made, *expires, now))
        else {
            return Ok(None);
        };
        if secret != right || wrong(&tx, now)? >= HOURLY {
            tx.execute("UPDATE code SET tries = tries - 1", [])?;
            tx.execute("DELETE FROM code WHERE tries <= 0", [])?;
            tx.execute("INSERT INTO wrong (time) VALUES (?1)", [now])?;
            note(&tx, now, None, "ask to pair", "wrong code")?;
            tx.commit()?;
            return Ok(None);
        }
        tx.execute("DELETE FROM code", [])?;
        tx.execute("DELETE FROM questions WHERE expires <= ?1", [now])?;
        let open: i64 = tx.query_row(
            "SELECT count(*) FROM questions WHERE device IS NULL",
            [],
            |r| r.get(0),
        )?;
        ensure!(
            open < QUESTIONS,
            "too many browsers are waiting for an answer"
        );
        let known: i64 = tx.query_row(
            "SELECT (SELECT count(*) FROM devices WHERE key = ?1)
                  + (SELECT count(*) FROM questions WHERE key = ?1)",
            [key],
            |r| r.get(0),
        )?;
        ensure!(known == 0, "a browser must use a new key for each pairing");
        let name = clean(name);
        let name = if name.is_empty() { "Browser" } else { &name };
        let id = hex(&random::<16>()?);
        tx.execute(
            "INSERT INTO questions (id, key, name, number, asked, expires)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, key, name, number, now, now + CODE],
        )?;
        note(&tx, now, None, "ask to pair", "waiting")?;
        tx.commit()?;
        Ok(Some(id))
    }

    /// Browsers that wait for a yes, the oldest first.
    pub fn requests(&self, now: i64) -> Result<Vec<Asking>> {
        let mut q = self.0.prepare(
            "SELECT id, name, asked, expires, number FROM questions
             WHERE device IS NULL ORDER BY asked, id",
        )?;
        let all = q.query_map([], |r| {
            Ok(Asking {
                id: r.get(0)?,
                name: r.get(1)?,
                asked: r.get(2)?,
                expires: r.get(3)?,
                number: r.get(4)?,
            })
        })?;
        let mut all = all.collect::<Result<Vec<_>, _>>()?;
        all.retain(|a| live(a.asked, a.expires, now));
        Ok(all)
    }

    /// The user's yes, on this computer, to exactly the question that showed
    /// `number`. Doing it again changes nothing.
    pub fn approve(&self, id: &str, number: &str, allow: Scope, now: i64) -> Result<Device> {
        let tx = self.change()?;
        let row = tx
            .query_row(
                "SELECT key, name, number, asked, expires, device FROM questions WHERE id = ?1",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .optional()?;
        let (key, name, shown, _, _, done) = row
            .filter(|q| live(q.3, q.4, now))
            .context("this browser no longer waits; make a new code and pair again")?;
        ensure!(
            shown == number,
            "the numbers are not the same; refuse this browser and pair again"
        );
        if let Some(done) = done {
            let d = one(&tx, &done, now)?;
            ensure!(d.scope == allow, "already approved with another choice");
            return Ok(d);
        }
        let many: i64 = tx.query_row(
            "SELECT count(*) FROM devices WHERE revoked IS NULL",
            [],
            |r| r.get(0),
        )?;
        ensure!(
            many < DEVICES,
            "{DEVICES} devices are paired already; revoke one you do not use"
        );
        let new = hex(&random::<16>()?);
        tx.execute(
            "INSERT INTO devices (id, key, name, scope, added, used, expires)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
            params![new, key, name, word(allow), now, now + UNUSED],
        )?;
        tx.execute(
            "UPDATE questions SET device = ?2 WHERE id = ?1",
            params![id, new],
        )?;
        note(&tx, now, Some(&new), "pair", word(allow))?;
        let d = one(&tx, &new, now)?;
        tx.commit()?;
        Ok(d)
    }

    pub fn refuse(&self, id: &str, now: i64) -> Result<()> {
        self.drop_question(id, "refused", now)
    }

    pub(crate) fn withdraw(&self, id: &str, now: i64) -> Result<()> {
        self.drop_question(id, "taken back", now)
    }

    fn drop_question(&self, id: &str, result: &str, now: i64) -> Result<()> {
        let tx = self.change()?;
        let n = tx.execute(
            "DELETE FROM questions WHERE id = ?1 AND device IS NULL",
            [id],
        )?;
        if n > 0 {
            note(&tx, now, None, "pair", result)?;
        } else {
            let paired = tx
                .query_row("SELECT 1 FROM questions WHERE id = ?1", [id], |_| Ok(()))
                .optional()?;
            ensure!(
                paired.is_none() || result != "refused",
                "this browser was approved already; revoke it instead"
            );
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn answer(&self, id: &str, now: i64) -> Result<Answer> {
        let row = self
            .0
            .query_row(
                "SELECT device, asked, expires FROM questions WHERE id = ?1",
                [id],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(match row {
            Some((Some(d), ..)) => match one(&self.0, &d, now) {
                Ok(d) if !d.expired => Answer::Yes(d),
                _ => Answer::No,
            },
            Some((None, asked, expires)) if live(asked, expires, now) => Answer::Waiting,
            _ => Answer::No,
        })
    }

    /// Paired devices, the newest first.
    pub fn list(&self, now: i64) -> Result<Vec<Device>> {
        let mut q = self.0.prepare(&format!(
            "SELECT {FIELDS} FROM devices WHERE revoked IS NULL ORDER BY added DESC, id"
        ))?;
        let all = q.query_map([], |r| device(r, now))?;
        Ok(all.collect::<Result<_, _>>()?)
    }

    pub fn rename(&self, id: &str, name: &str, now: i64) -> Result<Device> {
        let name = clean(name);
        ensure!(!name.is_empty(), "type a name");
        let tx = self.change()?;
        one(&tx, id, now)?;
        tx.execute(
            "UPDATE devices SET name = ?2 WHERE id = ?1",
            params![id, name],
        )?;
        note(&tx, now, Some(id), "rename", "done")?;
        let d = one(&tx, id, now)?;
        tx.commit()?;
        Ok(d)
    }

    /// Takes effect with the next message, also in sessions that are open.
    pub fn revoke(&self, id: &str, now: i64) -> Result<()> {
        let tx = self.change()?;
        let n = tx.execute(
            "UPDATE devices SET revoked = ?2 WHERE id = ?1 AND revoked IS NULL",
            params![id, now],
        )?;
        if n > 0 {
            note(&tx, now, Some(id), "revoke", "done")?;
        } else {
            tx.query_row("SELECT 1 FROM devices WHERE id = ?1", [id], |_| Ok(()))
                .optional()?
                .context("there is no such device")?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Also ends the code and refuses every browser that waits.
    pub fn revoke_all(&self, now: i64) -> Result<usize> {
        let tx = self.change()?;
        let n = tx.execute(
            "UPDATE devices SET revoked = ?1 WHERE revoked IS NULL",
            [now],
        )?;
        tx.execute("DELETE FROM code", [])?;
        tx.execute("DELETE FROM questions", [])?;
        note(&tx, now, None, "revoke all", "done")?;
        tx.commit()?;
        Ok(n)
    }

    /// Start a session for the device with this key, which renews it.
    pub(crate) fn begin(&self, key: &str, now: i64) -> Result<Result<Device, Refusal>> {
        let tx = self.change()?;
        let id: Option<String> = tx
            .query_row("SELECT id FROM devices WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        let Some(id) = id else {
            // Not recorded: anyone could fill the record this way.
            return Ok(Err(Refusal::Ended));
        };
        match one(&tx, &id, now) {
            Ok(d) if !d.expired => (),
            _ => {
                note_seldom(&tx, now, &id, "connect", "refused")?;
                tx.commit()?;
                return Ok(Err(Refusal::Ended));
            }
        }
        tx.execute(
            "UPDATE devices SET seen = ?2, used = ?2, expires = ?3 WHERE id = ?1",
            params![id, now, now + UNUSED],
        )?;
        note_seldom(&tx, now, &id, "connect", "done")?;
        let d = one(&tx, &id, now)?;
        tx.commit()?;
        Ok(Ok(d))
    }

    /// Whether the device still has access at this moment.
    pub(crate) fn access(&self, id: &str, now: i64) -> Result<bool> {
        Ok(one(&self.0, id, now).is_ok_and(|d| !d.expired))
    }

    pub(crate) fn saw(&self, id: &str, now: i64) -> Result<()> {
        // Once a minute is exact enough, and spares the disk.
        self.0.execute(
            "UPDATE devices SET seen = :now WHERE id = :id AND (seen IS NULL OR seen <= :now - 60)",
            named_params! {":now": now, ":id": id},
        )?;
        Ok(())
    }

    /// Ask before doing anything for a device. `what` is the name of the
    /// command for the record and must not come from the device.
    pub fn allow(&self, id: &str, need: Need, what: &'static str, now: i64) -> Result<()> {
        let tx = self.change()?;
        let d = one(&tx, id, now);
        let Ok(d) = d else {
            bail!("{}", Refusal::Ended);
        };
        let why = if d.expired {
            Some(Refusal::Ended.to_string())
        } else if d.scope.allows(need) {
            None
        } else if need == Need::Computer {
            Some("This can only be done on the computer itself.".into())
        } else {
            Some("This device may only look. Pair it again to let it ask and start work.".into())
        };
        let result = if why.is_some() { "refused" } else { "allowed" };
        if need == Need::Work && why.is_none() {
            note(&tx, now, Some(id), what, result)?;
        } else {
            note_seldom(&tx, now, id, what, result)?;
        }
        tx.commit()?;
        match why {
            Some(why) => bail!(why),
            None => Ok(()),
        }
    }

    /// The newest entries of the record first.
    pub fn history(&self, most: u32) -> Result<Vec<Event>> {
        let mut q = self.0.prepare(
            "SELECT time, device, name, what, result FROM events
             LEFT JOIN devices ON devices.id = device ORDER BY events.id DESC LIMIT ?1",
        )?;
        let all = q.query_map([most], |r| {
            Ok(Event {
                time: r.get(0)?,
                device: r.get(1)?,
                name: r.get(2)?,
                what: r.get(3)?,
                result: r.get(4)?,
            })
        })?;
        Ok(all.collect::<Result<_, _>>()?)
    }
}

fn wrong(db: &Connection, now: i64) -> Result<i64> {
    Ok(db.query_row(
        "SELECT count(*) FROM wrong WHERE time > ?1 - 3600",
        [now],
        |r| r.get(0),
    )?)
}

/// A device that is not revoked; it may have expired.
fn one(db: &Connection, id: &str, now: i64) -> Result<Device> {
    db.query_row(
        &format!("SELECT {FIELDS} FROM devices WHERE id = ?1 AND revoked IS NULL"),
        [id],
        |r| device(r, now),
    )
    .optional()?
    .context("there is no such device")
}

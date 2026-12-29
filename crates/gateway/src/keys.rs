//! Keys that programs use instead of a person's sign-in. The secret is shown
//! once; only its digest is kept. Also requests for approval, which a key can
//! make and only the person can decide.

use crate::{Code, Error, Place, Result, digest, random, runs};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Serialize;
use std::{
    fmt,
    path::Path,
    sync::{Mutex, MutexGuard},
};

const YEAR: i64 = 366 * 86_400;
const APPROVAL: i64 = 86_400;
const MOST_WAITING: i64 = 20;

const TABLES: &str = "
    CREATE TABLE keys (
        id TEXT PRIMARY KEY, account TEXT NOT NULL, project TEXT NOT NULL, name TEXT NOT NULL,
        digest TEXT NOT NULL UNIQUE, scopes TEXT NOT NULL, place TEXT NOT NULL,
        created INTEGER NOT NULL, expires INTEGER NOT NULL, most_units INTEGER,
        most_paid INTEGER NOT NULL, per_minute INTEGER NOT NULL, revoked INTEGER,
        minute INTEGER NOT NULL DEFAULT 0, hits INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE INDEX keys_of ON keys (account);
    CREATE TABLE approvals (
        id TEXT PRIMARY KEY, account TEXT NOT NULL, project TEXT NOT NULL,
        key TEXT NOT NULL REFERENCES keys, action TEXT NOT NULL, target TEXT NOT NULL,
        content TEXT NOT NULL, digest TEXT NOT NULL, created INTEGER NOT NULL,
        until INTEGER NOT NULL, state TEXT NOT NULL CHECK (state IN ('waiting', 'approved', 'refused'))
    ) STRICT;
    CREATE INDEX approvals_of ON approvals (account, state);";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Scope {
    #[serde(rename = "models")]
    Models,
    /// Start, read and cancel runs
    #[serde(rename = "run")]
    Run,
    /// Pass, usage and receipts of the account
    #[serde(rename = "usage")]
    Usage,
    #[serde(rename = "training")]
    Training,
    /// Ask for an approval, never give one
    #[serde(rename = "approval")]
    Approval,
}

impl Scope {
    pub const ALL: [Self; 5] = [
        Self::Models,
        Self::Run,
        Self::Usage,
        Self::Training,
        Self::Approval,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Models => "models",
            Self::Run => "run",
            Self::Usage => "usage",
            Self::Training => "training",
            Self::Approval => "approval",
        }
    }
}

/// What the owner decides about a new key
#[derive(Debug, Clone)]
pub struct NewKey {
    pub account: String,
    pub project: String,
    pub name: String,
    pub scopes: Vec<Scope>,
    /// How far away a model may be that sees what this key sends
    pub place: Place,
    pub expires: i64,
    /// Service units this key may use in its whole life
    pub most_units: Option<i64>,
    /// Bought credits it may use in its whole life, in millionths of a
    /// dollar. Zero: never.
    pub most_paid: i64,
    pub per_minute: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Key {
    pub id: String,
    pub account: String,
    pub project: String,
    pub name: String,
    pub scopes: Vec<Scope>,
    pub place: Place,
    pub created: i64,
    pub expires: i64,
    pub most_units: Option<i64>,
    pub most_paid: i64,
    pub per_minute: i64,
    pub revoked: Option<i64>,
}

/// Shown once. It does not appear in debug output.
#[derive(Clone)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Secret(hidden)")
    }
}

/// Who asks, after the key was checked
#[derive(Debug, Clone, PartialEq)]
pub struct Who {
    pub key: String,
    pub account: String,
    pub project: String,
    pub scopes: Vec<Scope>,
    pub place: Place,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Approval {
    pub id: String,
    pub project: String,
    pub key: String,
    pub action: String,
    pub target: String,
    pub content: String,
    /// Of everything above. A decision counts for exactly this.
    pub digest: String,
    pub until: i64,
    pub state: String,
}

pub struct Store(Mutex<Connection>);

const KEY: &str = "id, account, project, name, scopes, place, created, expires, most_units, \
                   most_paid, per_minute, revoked";

fn key(r: &Row) -> rusqlite::Result<Key> {
    let scopes: String = r.get(4)?;
    let place: String = r.get(5)?;
    Ok(Key {
        id: r.get(0)?,
        account: r.get(1)?,
        project: r.get(2)?,
        name: r.get(3)?,
        scopes: Scope::ALL
            .into_iter()
            .filter(|s| scopes.split(' ').any(|x| x == s.name()))
            .collect(),
        // An unknown word means the narrowest.
        place: Place::ALL
            .into_iter()
            .find(|p| p.name() == place)
            .unwrap_or(Place::ThisComputer),
        created: r.get(6)?,
        expires: r.get(7)?,
        most_units: r.get(8)?,
        most_paid: r.get(9)?,
        per_minute: r.get(10)?,
        revoked: r.get(11)?,
    })
}

fn short(what: &str, text: &str, most: usize) -> Result<()> {
    if text.trim().is_empty() || text.len() > most || text.chars().any(char::is_control) {
        return Err(Error::new(
            Code::Invalid,
            format!("{what} needs 1 to {most} plain characters"),
        ));
    }
    Ok(())
}

fn new_secret() -> Result<(Secret, String)> {
    let secret = random::<32>("lgr_")?;
    let kept = digest(&secret);
    Ok((Secret(secret), kept))
}

impl Store {
    pub fn open(home: &Path) -> Result<Self> {
        let tables = [TABLES, runs::TABLES].concat();
        Ok(Self(Mutex::new(learn::open_private(
            &home.join("gateway.db"),
            &[&tables],
        )?)))
    }

    pub(crate) fn db(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// All or nothing, and only one writer at a time
    pub(crate) fn change<T>(&self, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    pub fn create_key(&self, new: &NewKey, now: i64) -> Result<(Key, Secret)> {
        short("the account", &new.account, 100)?;
        short("the project", &new.project, 100)?;
        short("the name", &new.name, 100)?;
        let bad = |text| Err(Error::new(Code::Invalid, text));
        if new.scopes.is_empty() {
            return bad("choose at least one thing that the key may do");
        }
        if new.expires <= now || new.expires > now + YEAR {
            return bad("the key must end in the future, at most one year from now");
        }
        if new.most_units.is_some_and(|u| u < 0) || new.most_paid < 0 {
            return bad("a limit cannot be below zero");
        }
        if !(1..=10_000).contains(&new.per_minute) {
            return bad("allow 1 to 10000 requests per minute");
        }
        let id = random::<8>("key_")?;
        let (secret, kept) = new_secret()?;
        let scopes: Vec<_> = new.scopes.iter().map(|s| s.name()).collect();
        self.db().execute(
            "INSERT INTO keys (id, account, project, name, digest, scopes, place, created, expires,
                               most_units, most_paid, per_minute)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                id,
                new.account,
                new.project,
                new.name,
                kept,
                scopes.join(" "),
                new.place.name(),
                now,
                new.expires,
                new.most_units,
                new.most_paid,
                new.per_minute
            ],
        )?;
        Ok((self.key(&new.account, &id)?, secret))
    }

    pub fn key(&self, account: &str, id: &str) -> Result<Key> {
        self.db()
            .query_row(
                &format!("SELECT {KEY} FROM keys WHERE account = ? AND id = ?"),
                [account, id],
                key,
            )
            .optional()?
            .ok_or_else(|| Error::new(Code::Missing, "there is no such key"))
    }

    pub fn keys(&self, account: &str) -> Result<Vec<Key>> {
        let db = self.db();
        let mut q = db.prepare(&format!(
            "SELECT {KEY} FROM keys WHERE account = ? ORDER BY created, id"
        ))?;
        let rows = q.query_map([account], key)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// A new secret for the same key. The old one stops at once; limits and
    /// what was already used stay.
    pub fn rotate_key(&self, account: &str, id: &str, now: i64) -> Result<Secret> {
        self.key(account, id)?;
        let (secret, kept) = new_secret()?;
        let n = self.db().execute(
            "UPDATE keys SET digest = ?3
             WHERE account = ?1 AND id = ?2 AND revoked IS NULL AND expires > ?4",
            params![account, id, kept, now],
        )?;
        if n == 0 {
            return Err(Error::new(
                Code::Conflict,
                "this key has ended; create a new one",
            ));
        }
        Ok(secret)
    }

    pub fn revoke_key(&self, account: &str, id: &str, now: i64) -> Result<Key> {
        self.db().execute(
            "UPDATE keys SET revoked = ?3 WHERE account = ?1 AND id = ?2 AND revoked IS NULL",
            params![account, id, now],
        )?;
        self.key(account, id)
    }

    /// Returns how many keys this stopped.
    pub fn revoke_all_keys(&self, account: &str, now: i64) -> Result<usize> {
        Ok(self.db().execute(
            "UPDATE keys SET revoked = ?2 WHERE account = ?1 AND revoked IS NULL",
            params![account, now],
        )?)
    }

    /// For when an older copy of this database was put back. It may hold keys
    /// that were revoked and approvals that were refused or used since, so
    /// all of them end, in every account. Returns how many keys this stopped.
    pub fn after_restore(&self, now: i64) -> Result<usize> {
        self.change(|tx| {
            tx.execute(
                "UPDATE approvals SET state = 'refused' WHERE state != 'refused'",
                [],
            )?;
            Ok(tx.execute("UPDATE keys SET revoked = ? WHERE revoked IS NULL", [now])?)
        })
    }

    /// Check a key and count the request. Without a scope any valid key will do.
    pub fn enter(&self, secret: &str, scope: Option<Scope>, now: i64) -> Result<Who> {
        let who = self.change(|tx| {
            let k = tx
                .query_row(
                    &format!(
                        "SELECT {KEY} FROM keys
                         WHERE digest = ? AND revoked IS NULL AND expires > ?"
                    ),
                    params![digest(secret), now],
                    key,
                )
                .optional()?
                .ok_or_else(|| {
                    Error::new(
                        Code::Unauthorized,
                        "this key is not valid, was revoked or has ended",
                    )
                })?;
            let minute = now.div_euclid(60);
            let hits: i64 = tx.query_row(
                "UPDATE keys SET hits = CASE minute WHEN ?2 THEN hits + 1 ELSE 1 END, minute = ?2
                 WHERE id = ?1 RETURNING hits",
                params![k.id, minute],
                |r| r.get(0),
            )?;
            if hits > k.per_minute {
                return Err(Error {
                    reset: Some((minute + 1) * 60),
                    ..Error::new(Code::Busy, "too many requests with this key in one minute")
                });
            }
            Ok(Who {
                key: k.id,
                account: k.account,
                project: k.project,
                scopes: k.scopes,
                place: k.place,
            })
        })?;
        match scope {
            Some(s) if !who.scopes.contains(&s) => Err(Error::new(
                Code::Forbidden,
                format!("this key does not have the permission \"{}\"", s.name()),
            )),
            _ => Ok(who),
        }
    }

    /// Ask the person. This only puts the question on their list; the same
    /// question again is the same entry.
    pub fn request_approval(
        &self,
        who: &Who,
        action: &str,
        target: &str,
        content: &str,
        now: i64,
    ) -> Result<Approval> {
        let known = policy::Action::ALL
            .into_iter()
            .filter(|a| a.needs_approval());
        if !known.clone().any(|a| a.name() == action) {
            let names: Vec<_> = known.map(|a| a.name()).collect();
            return Err(Error::new(
                Code::Invalid,
                format!("the action must be one of: {}", names.join(", ")),
            ));
        }
        short("the target", target, 200)?;
        if content.trim().is_empty() || content.len() > 10_000 {
            return Err(Error::new(
                Code::Invalid,
                "the content must say exactly what will happen, in at most 10000 bytes",
            ));
        }
        let all = serde_json::to_string(&[&who.account, &who.key, action, target, content])?;
        let digest = digest(&all);
        let id = random::<16>("apr_")?;
        let id = self.change(|tx| {
            let same: Option<String> = tx
                .query_row(
                    "SELECT id FROM approvals
                     WHERE account = ? AND digest = ? AND state = 'waiting' AND until > ?",
                    params![who.account, digest, now],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(same) = same {
                return Ok(same);
            }
            let waiting: i64 = tx.query_row(
                "SELECT count(*) FROM approvals WHERE key = ? AND state = 'waiting' AND until > ?",
                params![who.key, now],
                |r| r.get(0),
            )?;
            if waiting >= MOST_WAITING {
                return Err(Error::new(
                    Code::Busy,
                    "too many questions of this key are waiting for an answer",
                ));
            }
            tx.execute(
                "INSERT INTO approvals VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'waiting')",
                params![
                    id,
                    who.account,
                    who.project,
                    who.key,
                    action,
                    target,
                    content,
                    digest,
                    now,
                    now + APPROVAL
                ],
            )?;
            Ok(id)
        })?;
        self.approval(&who.account, &id)
    }

    fn approval(&self, account: &str, id: &str) -> Result<Approval> {
        self.approvals(account)?
            .into_iter()
            .find(|a| a.id == id)
            .ok_or_else(|| Error::new(Code::Missing, "there is no such request"))
    }

    pub fn approvals(&self, account: &str) -> Result<Vec<Approval>> {
        let db = self.db();
        let mut q = db.prepare(
            "SELECT id, project, key, action, target, content, digest, until, state
             FROM approvals WHERE account = ? ORDER BY created, id",
        )?;
        let rows = q
            .query_map([account], |r| {
                Ok(Approval {
                    id: r.get(0)?,
                    project: r.get(1)?,
                    key: r.get(2)?,
                    action: r.get(3)?,
                    target: r.get(4)?,
                    content: r.get(5)?,
                    digest: r.get(6)?,
                    until: r.get(7)?,
                    state: r.get(8)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// The person's own yes or no, once, for exactly what they saw. Call this
    /// only from the person's own window: no key, route or tool leads here.
    pub fn decide(
        &self,
        account: &str,
        id: &str,
        digest: &str,
        yes: bool,
        now: i64,
    ) -> Result<Approval> {
        let n = self.db().execute(
            "UPDATE approvals SET state = ?4
             WHERE account = ?1 AND id = ?2 AND digest = ?3 AND state = 'waiting' AND until > ?5",
            params![
                account,
                id,
                digest,
                if yes { "approved" } else { "refused" },
                now
            ],
        )?;
        let a = self.approval(account, id)?;
        if n == 0 {
            return Err(Error::new(
                Code::Conflict,
                "this request was already decided, has ended or is about something else",
            ));
        }
        Ok(a)
    }
}

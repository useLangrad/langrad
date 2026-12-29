//! What would have an effect outside, waiting for a person.

use crate::{Automations, NotSetUp, Workflow, log, run::connector_of};
use anyhow::{Context, Result, anyhow, bail, ensure};
use policy::Gate;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// After this long, a delivery that was begun has an unknown outcome.
const DELIVERY: i64 = 5 * 60;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Outgoing {
    Message {
        connector: String,
        kind: String,
        to: String,
        text: String,
    },
    /// Whoever writes it must refuse if the file exists already, because the
    /// person was not shown what would be replaced.
    File { path: String, text: String },
}

impl Outgoing {
    fn action(&self) -> policy::Action {
        match self {
            Self::Message { .. } => policy::Action::Send,
            Self::File { .. } => policy::Action::WriteProject,
        }
    }

    fn short(&self) -> String {
        match self {
            Self::Message { connector, to, .. } => format!("message to {to} by {connector}"),
            Self::File { path, .. } => format!("write {path}"),
        }
    }
}

#[derive(Debug)]
pub enum Failure {
    /// Certainly nothing happened, so it may be tried again
    NotSent(String),
    /// It may have happened. It is not repeated.
    Unknown(String),
}

/// Carries out what a person approved.
pub trait Deliver {
    /// `key` is the same each time the same proposal is tried. A service that
    /// supports such keys then never does it twice. It must give up within
    /// a minute. Returns what the service answered.
    fn deliver(&self, key: &str, what: &Outgoing) -> Result<String, Failure>;
}

impl Deliver for NotSetUp {
    fn deliver(&self, _: &str, _: &Outgoing) -> Result<String, Failure> {
        Err(Failure::NotSent(
            "sending is not set up in this program".into(),
        ))
    }
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Proposal {
    pub id: i64,
    pub workflow: i64,
    pub workflow_name: String,
    pub run: i64,
    pub step: i64,
    pub content: Outgoing,
    /// Covers all of the content, where it comes from and when it expires
    pub digest: String,
    pub created: i64,
    pub expires: i64,
    /// waiting, approved, rejected, expired, withdrawn, sending, sent, failed,
    /// or unknown: it was begun and nobody can say whether it happened
    pub state: String,
    pub result: String,
}

/// A row with what is needed to compute its digest again
struct Stored {
    proposal: Proposal,
    again: i64,
    connector: Option<i64>,
    attempt: i64,
    approval: String,
    spec: String,
}

const STORED: &str =
    "SELECT p.id, r.workflow, r.spec, p.run, p.step, p.content, p.digest, p.created,
    p.expires, p.state, p.result, p.again, p.connector, p.attempt, p.approval
    FROM proposals p JOIN runs r ON r.id = p.run JOIN workflows w ON w.id = r.workflow";

fn read(r: &Row) -> rusqlite::Result<Stored> {
    fn json<T: serde::de::DeserializeOwned>(at: usize, text: &str) -> rusqlite::Result<T> {
        serde_json::from_str(text).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(at, rusqlite::types::Type::Text, e.into())
        })
    }
    let (spec, content): (String, String) = (r.get(2)?, r.get(5)?);
    Ok(Stored {
        proposal: Proposal {
            id: r.get(0)?,
            workflow: r.get(1)?,
            workflow_name: json::<Workflow>(2, &spec)?.name,
            run: r.get(3)?,
            step: r.get(4)?,
            content: json(5, &content)?,
            digest: r.get(6)?,
            created: r.get(7)?,
            expires: r.get(8)?,
            state: r.get(9)?,
            result: r.get(10)?,
        },
        again: r.get(11)?,
        connector: r.get(12)?,
        attempt: r.get(13)?,
        approval: r.get(14)?,
        spec,
    })
}

fn stored(db: &Connection, id: i64) -> Result<Stored> {
    db.query_row(&format!("{STORED} WHERE p.id = ?1"), [id], read)
        .optional()?
        .with_context(|| format!("there is no proposal {id}"))
}

fn digest(
    (run, step, again): (i64, i64, i64),
    connector: Option<i64>,
    content: &Outgoing,
    created: i64,
    expires: i64,
) -> Result<String> {
    let all = serde_json::to_vec(&(1, run, step, again, connector, content, created, expires))?;
    Ok(format!("{:x}", Sha256::digest(&all)))
}

impl Stored {
    fn digest(&self) -> Result<String> {
        let p = &self.proposal;
        let place = (p.run, p.step, self.again);
        digest(place, self.connector, &p.content, p.created, p.expires)
    }

    fn log(&self, db: &Connection, now: i64, text: &str) -> Result<()> {
        let p = &self.proposal;
        let text = format!("{}: {text}", p.content.short());
        log(db, p.workflow, Some(p.run), now, &text)
    }
}

pub(crate) fn propose(
    db: &Connection,
    (run, step, again): (i64, usize, i64),
    content: &Outgoing,
    now: i64,
    expires: i64,
) -> Result<i64> {
    let step = i64::try_from(step)?;
    let connector = match content {
        Outgoing::Message { connector, .. } => Some(connector_of(db, connector)?.0),
        Outgoing::File { .. } => None,
    };
    let digest = digest((run, step, again), connector, content, now, expires)?;
    db.execute(
        "INSERT INTO proposals (run, step, again, connector, content, digest, created, expires)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            run,
            step,
            again,
            connector,
            serde_json::to_string(content)?,
            digest,
            now,
            expires
        ],
    )?;
    Ok(db.last_insert_rowid())
}

impl Automations {
    pub fn proposal(&self, id: i64) -> Result<Proposal> {
        Ok(stored(&self.db, id)?.proposal)
    }

    /// Newest first; all, or only those a person has to decide.
    pub fn proposals(&self, only_waiting: bool, most: u32) -> Result<Vec<Proposal>> {
        let mut q = self.db.prepare(&format!(
            "{STORED} WHERE NOT ?1 OR p.state = 'waiting' ORDER BY p.id DESC LIMIT ?2"
        ))?;
        let all = q.query_map(params![only_waiting, most], |r| Ok(read(r)?.proposal))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    /// Approve exactly what was shown. `digest` is that of the proposal the
    /// person saw. Only call this for a person's own decision, never for
    /// anything that a worker, a message or a file asks.
    pub fn approve(&mut self, id: i64, digest: &str, now: i64) -> Result<()> {
        let tx = self.tx()?;
        let found = stored(&tx, id)?;
        let p = &found.proposal;
        ensure!(
            digest == p.digest && digest == found.digest()?,
            "this is not what was shown; look at the proposal again"
        );
        ensure!(p.expires > now, "this proposal has expired");
        if p.state == "approved" {
            return Ok(());
        }
        ensure!(
            p.state == "waiting",
            "this proposal cannot be approved, it is {}",
            p.state
        );
        tx.execute(
            "UPDATE proposals SET state = 'approved', approval = ?2, at = ?3 WHERE id = ?1",
            params![id, policy::approval(p.content.action(), digest), now],
        )?;
        found.log(&tx, now, "approved")?;
        tx.commit()?;
        Ok(())
    }

    /// Also takes back an approval, as long as nothing was sent.
    pub fn reject(&mut self, id: i64, now: i64) -> Result<()> {
        let tx = self.tx()?;
        let found = stored(&tx, id)?;
        let state = &found.proposal.state;
        if state == "rejected" {
            return Ok(());
        }
        ensure!(
            state == "waiting" || state == "approved",
            "this proposal cannot be rejected, it is {state}"
        );
        tx.execute(
            "UPDATE proposals SET state = 'rejected' WHERE id = ?1",
            [id],
        )?;
        found.log(&tx, now, "rejected")?;
        tx.commit()?;
        Ok(())
    }

    /// Propose the same content once more, after it failed, expired, was
    /// withdrawn or has an unknown outcome. It needs a new approval.
    pub fn propose_again(&mut self, id: i64, now: i64) -> Result<i64> {
        let tx = self.tx()?;
        let found = stored(&tx, id)?;
        let p = &found.proposal;
        ensure!(
            ["failed", "expired", "withdrawn", "unknown", "rejected"].contains(&p.state.as_str()),
            "this proposal is {}; there is no need to propose it again",
            p.state
        );
        let newest: i64 = tx.query_row(
            "SELECT MAX(again) FROM proposals WHERE run = ?1 AND step = ?2",
            [p.run, p.step],
            |r| r.get(0),
        )?;
        ensure!(
            newest == found.again,
            "it was already proposed again; look at the newer proposal"
        );
        let mut content = p.content.clone();
        if let Outgoing::Message {
            connector, kind, ..
        } = &mut content
        {
            *kind = connector_of(&tx, connector)?.1;
        }
        let spec: Workflow = serde_json::from_str(&found.spec)?;
        let place = (p.run, usize::try_from(p.step)?, newest + 1);
        let new = propose(&tx, place, &content, now, now + spec.approval_seconds)?;
        found.log(&tx, now, "proposed again")?;
        tx.commit()?;
        Ok(new)
    }

    pub(crate) fn expire(&mut self, now: i64) -> Result<()> {
        let tx = self.tx()?;
        for (which, state, text) in [
            (
                "p.state IN ('waiting', 'approved') AND p.expires <= ?1",
                "expired",
                "expired",
            ),
            (
                "p.state = 'sending' AND p.at < ?1",
                "unknown",
                "the program was stopped while sending; it may have happened and is not repeated",
            ),
        ] {
            let mut q = tx.prepare(&format!("{STORED} WHERE {which}"))?;
            let all: Vec<Stored> = q.query_map([now], read)?.collect::<rusqlite::Result<_>>()?;
            for found in all {
                tx.execute(
                    "UPDATE proposals SET state = ?2, result = ?3 WHERE id = ?1",
                    params![found.proposal.id, state, text],
                )?;
                found.log(&tx, now, text)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Carry out the next approved proposal, if there is one.
    pub fn deliver_next(
        &mut self,
        clock: &dyn Fn() -> i64,
        deliver: &dyn Deliver,
    ) -> Result<Option<Proposal>> {
        let now = clock();
        self.expire(now)?;
        let tx = self.tx()?;
        let found = tx
            .query_row(
                &format!(
                    "{STORED} WHERE p.state = 'approved' AND p.at <= ?1 AND NOT w.paused
                     ORDER BY p.at, p.id LIMIT 1"
                ),
                [now],
                read,
            )
            .optional()?;
        let Some(found) = found else {
            return Ok(None);
        };
        let id = found.proposal.id;
        let attempt = found.attempt + 1;
        // Noted before it happens, so after a crash it is never sent again.
        tx.execute(
            "UPDATE proposals SET state = 'sending', attempt = ?2, at = ?3 WHERE id = ?1",
            [id, attempt, now + DELIVERY],
        )?;
        tx.commit()?;

        let outcome = self.hand_over(&found, deliver);
        let now = clock();
        let spec: Workflow = serde_json::from_str(&found.spec)?;
        let tx = self.tx()?;
        let revoked: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM connectors WHERE id = ?1 AND revoked IS NOT NULL)",
            [found.connector],
            |r| r.get(0),
        )?;
        let wait = spec.retry.wait(attempt);
        let (state, at, text) = match outcome {
            Ok(text) => ("sent", now, text),
            Err(Failure::Unknown(why)) => ("unknown", now, why),
            Err(Failure::NotSent(why)) => match wait {
                _ if revoked => ("withdrawn", now, "the connector was revoked".into()),
                Some(wait) => ("approved", now + wait, why),
                None => ("failed", now, why),
            },
        };
        let text: String = text.chars().take(1000).collect();
        let n = tx.execute(
            "UPDATE proposals SET state = ?3, at = ?4, result = ?5
             WHERE id = ?1 AND attempt = ?2 AND state IN ('sending', 'unknown')",
            params![id, attempt, state, at, text],
        )?;
        if n == 1 {
            let word = if state == "approved" {
                "not sent, will be tried again"
            } else {
                state
            };
            found.log(&tx, now, &format!("{word}: {text}"))?;
        }
        tx.commit()?;
        Ok(Some(self.proposal(id)?))
    }

    /// Through the gate, which checks the approval against the content as it is
    /// now, and records it with everything else workers do.
    fn hand_over(&self, found: &Stored, deliver: &dyn Deliver) -> Result<String, Failure> {
        let p = &found.proposal;
        let mut outcome = None;
        let result = found.digest().and_then(|digest| {
            Gate::open(&self.home, &format!("automation {}", p.workflow_name))?.act_approved(
                p.content.action(),
                &p.content.short(),
                &digest,
                &found.approval,
                || {
                    let key = format!("langrad-{}", &digest[..32]);
                    let done = deliver.deliver(&key, &p.content);
                    let failed = done.is_err();
                    outcome = Some(done);
                    if failed {
                        bail!("not delivered");
                    }
                    Ok(())
                },
            )
        });
        match (outcome, result) {
            (Some(outcome), _) => outcome,
            (None, Err(e)) => Err(Failure::NotSent(format!("{e:#}"))),
            (None, Ok(())) => Err(Failure::Unknown(anyhow!("no outcome").to_string())),
        }
    }
}

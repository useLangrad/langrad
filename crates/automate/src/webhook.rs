//! Messages from other programs that start a workflow. This checks and notes
//! them; receiving them from the network is up to the caller.

use crate::{Automations, BIGGEST_INPUT, active, find, log, new_secret, note_run};
use anyhow::{Context, Result, ensure};
use hmac::{Hmac, Mac};
use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use sha2::Sha256;

/// Seconds that the clock of the sender may differ
pub const WINDOW: i64 = 5 * 60;

/// The same answer for a wrong signature and a workflow that does not exist,
/// so nobody can find out which ones there are.
pub const REFUSED: &str = "the signature of the message is wrong";

#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
pub enum Received {
    New(i64),
    /// The same message came before and started this run
    Repeated(i64),
}

/// Whether this computer could not save, so that the same may work later
pub fn is_trouble(e: &anyhow::Error) -> bool {
    e.chain()
        .any(|c| c.is::<rusqlite::Error>() || c.is::<std::io::Error>())
}

fn mac(secret: &str, message: &str, sent: i64, body: &[u8]) -> Hmac<Sha256> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any length makes a key");
    mac.update(format!("{message}.{sent}.").as_bytes());
    mac.update(body);
    mac
}

/// The signature a sender must give: HMAC-SHA256 with the secret (its text as
/// it is) over the id of the message, a dot, the time of sending in seconds
/// since 1970, a dot, and the body. Written in hex.
pub fn sign(secret: &str, message: &str, sent: i64, body: &[u8]) -> String {
    hex::encode(mac(secret, message, sent, body).finalize().into_bytes())
}

impl Automations {
    /// The secret for the program that sends to this workflow.
    pub fn webhook_secret(&self, id: i64) -> Result<String> {
        find(&self.db, id)?;
        Ok(self
            .db
            .query_row("SELECT secret FROM workflows WHERE id = ?1", [id], |r| {
                r.get(0)
            })?)
    }

    /// Make a new secret; the old one stops working at once.
    pub fn new_webhook_secret(&mut self, id: i64, now: i64) -> Result<String> {
        let secret = new_secret()?;
        let tx = self.tx()?;
        find(&tx, id)?;
        tx.execute(
            "UPDATE workflows SET secret = ?2 WHERE id = ?1",
            params![id, secret],
        )?;
        log(&tx, id, None, now, "new webhook secret")?;
        tx.commit()?;
        Ok(secret)
    }

    /// Take a message in. `message` is the id its sender gave it; the same id
    /// starts one run only, however often and with whatever time it comes.
    pub fn receive(
        &mut self,
        id: i64,
        message: &str,
        sent: i64,
        signature: &str,
        body: &[u8],
        now: i64,
    ) -> Result<Received> {
        ensure!(body.len() <= BIGGEST_INPUT, "the message is too big");
        // Without a dot, so that the signed text can be read in one way only.
        ensure!(
            (1..=100).contains(&message.len())
                && message
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "the id of a message may use up to 100 letters, digits, - and _"
        );
        let tx = self.tx()?;
        let refused = REFUSED;
        let secret: String = tx
            .query_row("SELECT secret FROM workflows WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .ok()
            .context(refused)?;
        let given = hex::decode(signature).ok().context(refused)?;
        mac(&secret, message, sent, body)
            .verify_slice(&given)
            .ok()
            .context(refused)?;
        ensure!(
            now.abs_diff(sent) <= WINDOW as u64,
            "the message is too old, or a clock is wrong"
        );
        let found = active(&tx, id)?;
        ensure!(
            found.0.workflow.trigger == crate::Trigger::Webhook,
            "this workflow is not started by messages"
        );
        let input: Value = serde_json::from_slice(body).context("the message is not JSON")?;
        ensure!(input.is_object(), "the message is not a JSON object");
        let (run, is_new) = note_run(&tx, &found, &format!("message:{message}"), &input, now)?;
        tx.commit()?;
        Ok(if is_new {
            Received::New(run)
        } else {
            Received::Repeated(run)
        })
    }
}

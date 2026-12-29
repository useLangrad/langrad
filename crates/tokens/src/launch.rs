//! Launching a coin on Robinhood Chain through the launchpad Pons. The user
//! has an account there and gives its key; Pons sends the transaction and pays
//! the gas, and the creator's fees go to the wallet of that account. Nothing
//! here holds a wallet key or money.
//!
//! Written from <https://docs.ponsfamily.com>, read on 29 December 2026.

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    thread,
    time::{Duration, Instant},
};

const API: &str = "https://launchapi.ponsfamily.com/v1";
pub const KEYS: &str = "https://ponsfamily.com/profile/api-keys";
const MOST_IMAGE: usize = 5_000_000;

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub name: String,
    pub symbol: String,
    #[serde(skip)]
    pub image: Vec<u8>,
    /// Percent of each trade for the creator, 0 to 10, beside the usual fee
    pub creator_tax: f64,
    pub website: Option<String>,
    pub twitter: Option<String>,
    pub telegram: Option<String>,
}

impl Plan {
    pub fn check(&self) -> Result<()> {
        let plain = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ');
        ensure!(
            (1..=32).contains(&self.name.len())
                && plain(&self.name)
                && self.name.trim() == self.name
                && !self.name.contains("  "),
            "the name takes letters, digits and single spaces, 32 at most"
        );
        ensure!(
            (1..=10).contains(&self.symbol.len())
                && self
                    .symbol
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
            "the ticker takes capital letters and digits, 10 at most"
        );
        let picture = self.image.starts_with(b"\x89PNG")
            || self.image.starts_with(&[0xff, 0xd8, 0xff])
            || (self.image.starts_with(b"RIFF") && self.image.get(8..12) == Some(b"WEBP"));
        ensure!(picture, "the picture must be a PNG, JPEG or WebP file");
        ensure!(
            self.image.len() <= MOST_IMAGE,
            "the picture is larger than 5 MB"
        );
        ensure!(
            (0.0..=10.0).contains(&self.creator_tax),
            "the creator's part of a trade is between 0 and 10 percent"
        );
        Ok(())
    }

    fn body(&self) -> Value {
        let mut socials = serde_json::Map::new();
        for (k, v) in [
            ("website", &self.website),
            ("twitter", &self.twitter),
            ("telegram", &self.telegram),
        ] {
            if let Some(v) = v {
                socials.insert(k.into(), json!(v));
            }
        }
        let mut body = json!({
            "name": self.name,
            "symbol": self.symbol,
            "image_base64": STANDARD.encode(&self.image),
            "creator_tax_bps": (self.creator_tax * 100.0).round() as u32,
        });
        if !socials.is_empty() {
            body["socials"] = Value::Object(socials);
        }
        body
    }

    /// The same plan has the same number, so that asking twice after a lost
    /// connection launches once. `try_number` begins a new attempt.
    fn number(&self, try_number: &str) -> String {
        let digest = Sha256::digest(format!("{}\0{try_number}", self.body()));
        digest[..16].iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// The connection to Pons, so that tests need none
pub trait Desk {
    /// Status and answer. `once` marks a request that must not happen twice.
    fn ask(&self, path: &str, body: Option<&Value>, once: Option<&str>) -> Result<(u16, Value)>;
}

pub struct Pons {
    key: String,
    agent: ureq::Agent,
}

impl Pons {
    pub fn new(key: &str) -> Result<Self> {
        let key = key.trim();
        ensure!(
            key.starts_with("pons_")
                && key.len() < 200
                && key.bytes().all(|b| b.is_ascii_graphic()),
            "this is not a key of Pons; it begins with pons_. Never paste the key of a wallet"
        );
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(60)))
            .max_redirects(0)
            .https_only(true)
            .http_status_as_error(false)
            .user_agent("langrad")
            .build()
            .into();
        Ok(Self {
            key: key.into(),
            agent,
        })
    }
}

impl Desk for Pons {
    fn ask(&self, path: &str, body: Option<&Value>, once: Option<&str>) -> Result<(u16, Value)> {
        let url = format!("{API}{path}");
        let key = format!("Bearer {}", self.key);
        let mut answer = match body {
            Some(b) => {
                let mut r = self
                    .agent
                    .post(&url)
                    .header("Authorization", &key)
                    .header("Content-Type", "application/json");
                if let Some(once) = once {
                    r = r.header("Idempotency-Key", once);
                }
                r.send(b.to_string())
            }
            None => self.agent.get(&url).header("Authorization", &key).call(),
        }
        .map_err(|_| anyhow::anyhow!("Pons did not answer"))?;
        let status = answer.status().as_u16();
        let text = answer
            .body_mut()
            .with_config()
            .limit(1 << 20)
            .read_to_string()?;
        let v = serde_json::from_str(&text)
            .with_context(|| format!("Pons gave no usable answer ({status})"))?;
        Ok((status, v))
    }
}

fn plain(v: &Value) -> String {
    let text = v.as_str().unwrap_or("no reason");
    text.chars().filter(|c| !c.is_control()).take(300).collect()
}

/// The launch did not and will not happen; a new attempt makes a new one.
#[derive(Debug)]
pub struct Decided(pub String);

impl std::fmt::Display for Decided {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Decided {}

fn good((status, v): (u16, Value)) -> Result<Value> {
    if (200..300).contains(&status) {
        return Ok(v);
    }
    let e = &v["error"];
    let mut text = format!(
        "Pons refused ({}): {}",
        plain(&e["code"]),
        plain(&e["message"])
    );
    if let Some(s) = e["retry_after"].as_u64() {
        text += &format!(" Try again in {s} seconds.");
    }
    if (400..500).contains(&status) {
        return Err(Decided(text).into());
    }
    bail!(text)
}

/// Lets Pons check and simulate the launch. Nothing is sent to the chain.
pub fn rehearse(desk: &dyn Desk, plan: &Plan) -> Result<Value> {
    plan.check()?;
    good(desk.ask("/launches/preview", Some(&plan.body()), None)?)
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Launched {
    pub id: String,
    pub token: String,
    pub transaction: String,
}

/// Launches for real. Call only after the user confirmed exactly this plan.
/// A launch that was accepted cannot be taken back.
pub fn launch(
    desk: &dyn Desk,
    plan: &Plan,
    try_number: &str,
    most: Duration,
    mut say: impl FnMut(&str),
) -> Result<Launched> {
    plan.check()?;
    let once = plan.number(try_number);
    let send = || desk.ask("/launches", Some(&plan.body()), Some(&once));
    // The connection may break after Pons accepted. The same number then gives
    // the same launch, so asking once more is safe.
    let first = good(send().or_else(|_| {
        thread::sleep(Duration::from_secs(2));
        send()
    })?)?;
    let id = first["id"]
        .as_str()
        .filter(|i| i.len() < 80 && i.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .context("Pons gave the launch no number")?
        .to_string();
    let wait = first["poll_after_ms"].as_u64().unwrap_or(2000);
    let wait = Duration::from_millis(wait.min(10_000));
    let start = Instant::now();
    let mut told = String::new();
    loop {
        // A single failed look means nothing; the launch goes on without us.
        if let Ok(v) = desk
            .ask(&format!("/launches/{id}"), None, None)
            .and_then(good)
        {
            let status = plain(&v["status"]);
            if status != told {
                say(&status);
                told.clone_from(&status);
            }
            match &*status {
                "confirmed" => {
                    return Ok(Launched {
                        token: chain::value::address(v["token"].as_str().unwrap_or(""))?,
                        transaction: plain(&v["tx_hash"]),
                        id,
                    });
                }
                "failed" => {
                    let text = format!("the launch failed: {}", plain(&v["error"]["code"]));
                    return Err(Decided(text).into());
                }
                "expired" => {
                    let text =
                        "Pons did not send it in time. Nothing was launched; you can try again";
                    return Err(Decided(text.into()).into());
                }
                _ => {}
            }
        }
        ensure!(
            start.elapsed() < most,
            "launch {id} is not decided yet. Look at your profile on ponsfamily.com before you try again"
        );
        thread::sleep(wait);
    }
}

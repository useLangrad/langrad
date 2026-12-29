//! A public record of who made a worker and which versions it has.
//!
//! The record is a contract on Robinhood Chain without an owner and without
//! money. It stores fingerprints only, never a worker or a name. Langrad
//! prepares entries and reads them; people send them with their own wallets.

#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use chain::{
    node::{Ask, Node},
    value::{address, topic, unpadded},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

/// SHA-256 of the contract's code as the chain writes it. Only a contract
/// with exactly this code is used.
const CODE: &str = "2ca2c9495f5846338048c4480bb5358e886cc1e0e31403748cf4a464add9364f";

fn sha256(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}

/// The fingerprint of a trained version. It fits only this file together with
/// this model, and nothing about either can be read from it.
pub fn fingerprint(model: &str, adapter_sha256: &str) -> Result<String> {
    ensure!(
        adapter_sha256.len() == 64 && adapter_sha256.bytes().all(|b| b.is_ascii_hexdigit()),
        "not a SHA-256 digest"
    );
    ensure!(!model.is_empty() && !model.contains('\n'), "not a model");
    Ok(format!(
        "0x{}",
        sha256(&format!(
            "langrad worker version 1\n{model}\n{}\n",
            adapter_sha256.to_lowercase()
        ))
    ))
}

fn call(function: &str, words: &[String]) -> String {
    let mut data = topic(function)[..10].to_string();
    for w in words {
        data += &format!("{:0>64}", w.trim_start_matches("0x"));
    }
    data
}

fn word(n: u64) -> String {
    format!("{n:x}")
}

/// An entry that a wallet can send. It moves no money and costs only gas.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Entry {
    /// The sender becomes the creator; this is version 1
    Register {
        fingerprint: String,
    },
    AddVersion {
        id: u64,
        fingerprint: String,
    },
    /// For ever
    Revoke {
        id: u64,
        version: u64,
    },
}

impl Entry {
    pub fn data(&self) -> String {
        match self {
            Self::Register { fingerprint } => {
                call("register(bytes32)", std::slice::from_ref(fingerprint))
            }
            Self::AddVersion { id, fingerprint } => call(
                "addVersion(uint256,bytes32)",
                &[word(*id), fingerprint.clone()],
            ),
            Self::Revoke { id, version } => call(
                "revokeVersion(uint256,uint256)",
                &[word(*id), word(*version)],
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Agent {
    pub id: u64,
    pub creator: String,
    pub owner: String,
    pub versions: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Version {
    pub number: u64,
    pub fingerprint: String,
    pub revoked: bool,
}

/// The contract, read through a chain service
pub struct Contract<'a> {
    node: &'a dyn Node,
    pub address: String,
}

impl<'a> Contract<'a> {
    /// Refuses a contract with any other code.
    pub fn open(node: &'a dyn Node, at: &str) -> Result<Self> {
        let at = address(at)?;
        let code = node.ask(&Ask::Code(&at))?;
        let code = code.as_str().context("the chain service gave no code")?;
        ensure!(
            sha256(&code.to_lowercase()) == CODE,
            "there is no registry of workers at {at}"
        );
        Ok(Self { node, address: at })
    }

    /// The 32-byte words of an answer
    fn read(&self, function: &str, words: &[String], expected: usize) -> Result<Vec<String>> {
        let answer = self
            .node
            .ask(&Ask::Read(&self.address, &call(function, words)))?;
        let digits = answer
            .as_str()
            .and_then(|a| a.strip_prefix("0x"))
            .context("the chain service gave no usable answer")?;
        ensure!(
            digits.len() == 64 * expected && digits.bytes().all(|b| b.is_ascii_hexdigit()),
            "the chain service gave no usable answer"
        );
        Ok((0..expected)
            .map(|i| digits[64 * i..64 * (i + 1)].to_lowercase())
            .collect())
    }

    pub fn agent(&self, id: u64) -> Result<Option<Agent>> {
        let w = self.read("agents(uint256)", &[word(id)], 4)?;
        // An address does not fit into a number of 128 bits.
        let creator = unpadded(&w[0])?;
        if creator[2..].bytes().all(|b| b == b'0') {
            return Ok(None);
        }
        Ok(Some(Agent {
            id,
            creator,
            owner: unpadded(&w[1])?,
            versions: whole(&w[3])?,
        }))
    }

    pub fn version(&self, id: u64, number: u64) -> Result<Option<Version>> {
        let w = self.read("versions(uint256,uint256)", &[word(id), word(number)], 2)?;
        if w[0].bytes().all(|b| b == b'0') {
            return Ok(None);
        }
        Ok(Some(Version {
            number,
            fingerprint: format!("0x{}", w[0]),
            revoked: whole(&w[1])? != 0,
        }))
    }

    /// The version of this agent with this fingerprint
    pub fn find(&self, id: u64, fingerprint: &str) -> Result<Option<Version>> {
        let w = self.read(
            "versionOf(uint256,bytes32)",
            &[word(id), fingerprint.to_string()],
            1,
        )?;
        match whole(&w[0])? {
            0 => Ok(None),
            n => self.version(id, n),
        }
    }

    pub fn count(&self) -> Result<u64> {
        whole(&self.read("agentCount()", &[], 1)?[0])
    }

    /// The agent that this wallet registered with this fingerprint, among
    /// those with a number above `after`. The newest one wins.
    pub fn registered(&self, after: u64, by: &str, fingerprint: &str) -> Result<Option<u64>> {
        let by = address(by)?;
        // Few others register in the minutes between two looks.
        for id in (after + 1..=self.count()?).rev().take(200) {
            if self.agent(id)?.is_some_and(|a| a.creator == by)
                && self.find(id, fingerprint)?.is_some_and(|v| v.number == 1)
            {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }
}

fn whole(word: &str) -> Result<u64> {
    let digits = word.trim_start_matches('0');
    ensure!(digits.len() <= 16, "a number that is too large");
    Ok(if digits.is_empty() {
        0
    } else {
        u64::from_str_radix(digits, 16)?
    })
}

/// What this computer remembers. Everything else is asked from the chain.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notes {
    /// Address of the contract
    pub contract: Option<String>,
    /// Number in the registry of each worker
    #[serde(default)]
    pub workers: BTreeMap<String, u64>,
    /// First registrations that were sent and not seen on the chain yet: the
    /// number of agents before, and the wallet. Without this, asking again
    /// would register a worker twice.
    #[serde(default)]
    pub sent: BTreeMap<String, (u64, String)>,
}

impl Notes {
    pub fn load(home: &Path) -> Result<Self> {
        match fs::read(home.join("registry.json")) {
            Ok(raw) => serde_json::from_slice(&raw).context("registry.json is damaged"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).context("reading registry.json"),
        }
    }

    pub fn save(&self, home: &Path) -> Result<()> {
        fs::create_dir_all(home)?;
        let new = home.join("registry.json.new");
        fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        fs::rename(new, home.join("registry.json"))?;
        Ok(())
    }
}

/// What a wallet is asked to send
pub fn transaction(contract: &str, entry: &Entry) -> Value {
    serde_json::json!({"to": contract, "data": entry.data(), "value": "0x0"})
}

//! Questions to a chain service. Every question is one of [`Ask`], and all of
//! them only read. There is no way to send a transaction, and nothing here
//! ever holds a key.

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::time::Duration;

/// Which chain, by its public number
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    Main,
    Test,
}

impl Network {
    pub const ALL: [Self; 2] = [Self::Main, Self::Test];

    pub fn number(self) -> u64 {
        match self {
            Self::Main => 4663,
            Self::Test => 46630,
        }
    }

    pub fn from_number(n: u64) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|x| x.number() == n)
            .with_context(|| format!("unknown chain number {n}"))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "Robinhood Chain",
            Self::Test => "Robinhood Chain Testnet",
        }
    }

    /// The public service of the chain itself. It limits how often one asks.
    pub fn service(self) -> &'static str {
        match self {
            Self::Main => "https://rpc.mainnet.chain.robinhood.com",
            Self::Test => "https://rpc.testnet.chain.robinhood.com",
        }
    }

    /// Where a person can look at a transaction
    pub fn explorer(self) -> &'static str {
        match self {
            Self::Main => "https://robinhoodchain.blockscout.com",
            Self::Test => "https://explorer.testnet.chain.robinhood.com",
        }
    }
}

pub enum Ask<'a> {
    ChainNumber,
    /// `latest` or `finalized`
    Block(&'a str),
    Balance(&'a str),
    /// How many transactions an address has sent
    Sent(&'a str),
    Code(&'a str),
    Slot(&'a str, &'a str),
    /// Run a reading function of a contract, such as the symbol of a token
    Read(&'a str, &'a str),
    /// The same as it was at a block, given in hexadecimal
    ReadAt(&'a str, &'a str, &'a str),
    Logs {
        from: u64,
        to: u64,
        contracts: Option<&'a [String]>,
        topics: Value,
    },
}

impl Ask<'_> {
    pub fn question(&self) -> (&'static str, Value) {
        match self {
            Self::ChainNumber => ("eth_chainId", json!([])),
            Self::Block(tag) => ("eth_getBlockByNumber", json!([tag, false])),
            Self::Balance(a) => ("eth_getBalance", json!([a, "latest"])),
            Self::Sent(a) => ("eth_getTransactionCount", json!([a, "latest"])),
            Self::Code(a) => ("eth_getCode", json!([a, "latest"])),
            Self::Slot(a, slot) => ("eth_getStorageAt", json!([a, slot, "latest"])),
            Self::Read(to, data) => ("eth_call", json!([{"to": to, "data": data}, "latest"])),
            Self::ReadAt(to, data, at) => ("eth_call", json!([{"to": to, "data": data}, at])),
            Self::Logs {
                from,
                to,
                contracts,
                topics,
            } => {
                let mut q = json!({"fromBlock": format!("0x{from:x}"), "toBlock": format!("0x{to:x}"), "topics": topics});
                if let Some(c) = contracts {
                    q["address"] = json!(c);
                }
                ("eth_getLogs", json!([q]))
            }
        }
    }
}

/// The service understood the question and refused it, for example because the
/// answer would be too long.
#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "the chain service refused: {}", self.0)
    }
}

impl std::error::Error for Refused {}

pub trait Node {
    fn ask(&self, q: &Ask) -> Result<Value>;
}

pub struct Service {
    url: String,
    agent: ureq::Agent,
}

impl Service {
    pub fn new(url: &str) -> Result<Self> {
        ensure!(
            url.starts_with("https://"),
            "the chain service must use https"
        );
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .max_redirects(0)
            .https_only(true)
            .http_status_as_error(false)
            .build()
            .into();
        Ok(Self {
            url: url.to_string(),
            agent,
        })
    }
}

impl Node for Service {
    fn ask(&self, q: &Ask) -> Result<Value> {
        let (method, params) = q.question();
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        // The address is left out of messages: it can hold a paid key.
        let mut answer = self
            .agent
            .post(&self.url)
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .map_err(|_| anyhow::anyhow!("the chain service did not answer"))?;
        let status = answer.status().as_u16();
        ensure!(
            status != 429,
            "the chain service is asked too often; the next check continues here"
        );
        let text = answer
            .body_mut()
            .with_config()
            .limit(32 << 20)
            .read_to_string()
            .map_err(|_| anyhow::anyhow!("the chain service broke off its answer"))?;
        read(status, &text)
    }
}

fn read(status: u16, text: &str) -> Result<Value> {
    let v: Value = serde_json::from_str(text)
        .map_err(|_| anyhow::anyhow!("the chain service gave no usable answer ({status})"))?;
    if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
        let words: String = e["message"]
            .as_str()
            .unwrap_or("no reason")
            .chars()
            .filter(|c| !c.is_control())
            .take(160)
            .collect();
        return Err(Refused(words).into());
    }
    match v.get("result") {
        Some(r) => Ok(r.clone()),
        None => bail!("the chain service gave no usable answer ({status})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_question_only_reads() {
        let topics = json!([]);
        for q in [
            Ask::ChainNumber,
            Ask::Block("latest"),
            Ask::Balance("a"),
            Ask::Sent("a"),
            Ask::Code("a"),
            Ask::Slot("a", "b"),
            Ask::Read("a", "b"),
            Ask::ReadAt("a", "b", "0x1"),
            Ask::Logs {
                from: 1,
                to: 2,
                contracts: None,
                topics,
            },
        ] {
            let method = q.question().0;
            assert!(
                method.starts_with("eth_get") || ["eth_chainId", "eth_call"].contains(&method),
                "{method}"
            );
        }
    }

    #[test]
    fn answers_are_checked() {
        assert_eq!(read(200, r#"{"result":"0x1"}"#).unwrap(), "0x1");
        let no = read(200, r#"{"error":{"message":"too\nmany"}}"#).unwrap_err();
        assert_eq!(no.downcast_ref::<Refused>().unwrap().0, "toomany");
        assert!(read(502, "<html>").is_err());
        assert!(read(200, "{}").is_err());
        assert!(Service::new("http://example.org").is_err());
    }
}

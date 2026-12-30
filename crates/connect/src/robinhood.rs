//! Facts about a wallet or a token on Robinhood Chain, read with the code of
//! `chain` and `tokens`. It only reads, gives no advice and no verdict.

use crate::{Connector, Output, Tool, text::one_line};
use anyhow::{Context, Result, bail};
use chain::{
    node::{Ask, Network, Node},
    value::{address, decimal, number, shown},
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap};
use tokens::Report;

/// The chain service to ask, and its name for the person
pub struct Outside<'a> {
    pub node: &'a dyn Node,
    /// The host of the service, without the rest of its address, which can
    /// hold a paid key
    pub host: &'a str,
}

pub struct Robinhood<'a> {
    pub outside: Option<&'a Outside<'a>>,
}

/// Passes questions on and counts them, so that the person sees what was sent.
struct Counted<'a> {
    node: &'a dyn Node,
    asked: RefCell<BTreeMap<&'static str, usize>>,
}

impl Node for Counted<'_> {
    fn ask(&self, q: &Ask) -> Result<Value> {
        *self.asked.borrow_mut().entry(q.question().0).or_default() += 1;
        self.node.ask(q)
    }
}

fn text_of(v: &Value) -> Result<&str> {
    v.as_str().context("the chain service left something out")
}

fn wallet(node: &dyn Node, a: &str) -> Result<String> {
    let block = number(text_of(&node.ask(&Ask::Block("latest"))?["number"])?)?;
    let balance = decimal(text_of(&node.ask(&Ask::Balance(a))?)?)?;
    let sent = number(text_of(&node.ask(&Ask::Sent(a))?)?)?;
    let code = node.ask(&Ask::Code(a))?;
    let code = text_of(&code)?;
    // A wallet that lends its address to a program is a wallet.
    let kind = if code.len() > 2 && !code.starts_with("0xef0100") {
        "a contract (a program is stored at this address)"
    } else {
        "a wallet (no program is stored at this address)"
    };
    Ok(format!(
        "Address {a} on {}, at block {block}\n\
         Balance: {} ETH\n\
         Transactions sent from it: {sent}\n\
         Kind: {kind}\n\
         These are facts read from the chain, not advice.\n",
        Network::Main.name(),
        shown(&balance, 18),
    ))
}

fn yes_no(known: Option<bool>) -> &'static str {
    match known {
        Some(true) => "yes",
        Some(false) => "no",
        None => "not known",
    }
}

/// The report as plain lines. Every number is the one `tokens` added up.
pub fn token_text(r: &Report) -> String {
    let symbol = match r.symbol.as_str() {
        "" => "without a symbol".to_string(),
        s => format!("with the symbol {s}"),
    };
    let mut out = format!(
        "Token {} {symbol} on {}, at block {}\n\
         Supply: {}\nTransfers: {}\nHolders: {}\n",
        r.token,
        Network::Main.name(),
        r.block,
        r.supply,
        r.transfers,
        r.holders
    );
    out.push_str("Largest holders, with their percent of all tokens:\n");
    for h in r.top.iter().take(10) {
        out.push_str(&format!("- {} {:.2} % ({})\n", h.address, h.share, h.kind));
    }
    match &r.creator {
        Some(c) => out.push_str(&format!(
            "Creator: {}, holds {:.2} %, has sent away {:.2} %, launched {} other tokens in about the last 13 days\n",
            c.address, c.holds, c.sent, c.other_launches
        )),
        None => out.push_str("Creator: not known\n"),
    }
    for (wallets, share) in r.groups.iter().take(3) {
        out.push_str(&format!(
            "{} wallets that sent this token to each other hold {share:.2} % together\n",
            wallets.len()
        ));
    }
    out.push_str(&format!(
        "Held by wallets that got it in the first seconds: {:.2} %\n\
         In the pool or not sold yet: {:.2} %\n\
         Pool locked: {}\n\
         Owner of the contract: {}\n\
         The code of the contract can be changed: {}\n\
         More tokens were made after the start: {}\n",
        r.early,
        r.pool,
        yes_no(r.pool_locked),
        r.owner.as_deref().unwrap_or("none named"),
        yes_no(Some(r.code_can_change)),
        yes_no(Some(r.made_later)),
    ));
    for u in &r.unknown {
        out.push_str(&format!("Not known: {u}\n"));
    }
    out.push_str("These are facts read from the chain, not advice.\n");
    out
}

pub fn tools() -> Vec<Tool> {
    let sends = "Sends the address you give, in read-only questions, to the chain service. The service also sees the internet address of this computer, as every website does. Nothing else is sent: not your question, not the chat, no key.";
    let input = |about: &str| {
        json!({"type": "object", "required": ["address"], "properties": {"address": {"type": "string",
            "description": about}}})
    };
    vec![
        Tool {
            name: "wallet".into(),
            description: "Facts about one address: its ETH balance, how many transactions it sent, and whether it is a wallet or a contract.".into(),
            input: input("A public address: 0x and 40 letters or digits. Never a private key."),
            sends: sends.into(),
        },
        Tool {
            name: "token".into(),
            description: "Facts about one token: supply, holders, largest holders, creator and who controls the contract, added up from its transfers. This can take a minute.".into(),
            input: input("The contract address of the token: 0x and 40 letters or digits."),
            sends: sends.into(),
        },
    ]
}

impl Connector for Robinhood<'_> {
    fn id(&self) -> &'static str {
        "robinhood"
    }

    fn name(&self) -> &'static str {
        "Robinhood Chain"
    }

    fn about(&self) -> &'static str {
        "Reads public facts about a wallet or a token from Robinhood Chain. It only reads: it never needs a key, cannot move money, and gives no advice."
    }

    fn tools(&self) -> Vec<Tool> {
        tools()
    }

    /// Refuses what could be a private key or a recovery phrase without
    /// repeating it, before anything is recorded or sent.
    fn check(&self, tool: &str, input: &Value) -> Result<String> {
        if !["wallet", "token"].contains(&tool) {
            bail!(
                "the connector Robinhood Chain has no tool {}",
                one_line(tool)
            );
        }
        address(input["address"].as_str().unwrap_or_default())
    }

    fn call(&self, tool: &str, input: &Value) -> Result<Output> {
        let a = self.check(tool, input)?;
        let outside = self.outside.context("there is no chain service")?;
        let node = Counted {
            node: outside.node,
            asked: RefCell::default(),
        };
        let text = match tool {
            "wallet" => wallet(&node, &a),
            _ => tokens::look(&node, &a, None).map(|r| token_text(&r)),
        };
        let asked = node.asked.borrow();
        let questions: Vec<String> = asked.iter().map(|(q, n)| format!("{q} ({n})")).collect();
        let sent = format!(
            "To {}: the address {a}, in these read-only questions: {}",
            outside.host,
            questions.join(", ")
        );
        // What was sent before a failure was sent all the same.
        let text = text.with_context(|| {
            format!(
                "the lookup did not finish after {} questions about this address to {}",
                asked.values().sum::<usize>(),
                outside.host
            )
        })?;
        Ok(Output {
            text,
            sent: vec![sent],
            removed: 0,
        })
    }
}

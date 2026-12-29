//! An API for other programs on this computer, with the workers and models
//! that are installed here. Nothing leaves the computer, and nothing is charged.

use crate::mind::{CONTEXT, Mind, Question, Which};
use anyhow::{Context, Result};
use clap::Subcommand;
use engine::{
    chat::{Device, Turn, conversation_tokens},
    sample::SamplerConfig,
    tokenizer::Tokenizer,
};
use gateway::{
    Billing, Call, Code, Done, End, Error, Gateway, Limits, Message, Model, Models, NewKey, Pass,
    Place, Receipt, Reserve, Role, Scope, Settled, Store, Usage, Used, http, mcp,
};
use learn::versions::Workers;
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

const ACCOUNT: &str = "me";
const PROJECT: &str = "default";
const MOST_ANSWER: u64 = 4096;

#[derive(Subcommand)]
pub enum Api {
    /// Answer programs on this computer until Ctrl-C
    Serve {
        #[arg(long, default_value_t = 8787)]
        port: u16,
        /// auto, cpu or gpu
        #[arg(long, default_value = "auto")]
        device: Device,
    },
    /// Make a key for one program. It is shown once.
    Key {
        /// What the key is for
        name: String,
        /// How long it works
        #[arg(long, default_value_t = 90, value_parser = clap::value_parser!(i64).range(1..=365))]
        days: i64,
        #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(i64).range(1..=6000))]
        per_minute: i64,
    },
    /// List the keys, without their secret part
    Keys,
    /// Stop a key from working
    Revoke { id: String },
    /// Speak MCP over standard input and output, for programs that start this
    /// one. The key is read from the variable LANGRAD_KEY.
    Mcp {
        /// auto, cpu or gpu
        #[arg(long, default_value = "auto")]
        device: Device,
    },
}

struct Local {
    mind: Mind,
    /// For counting without loading a whole model
    words: Mutex<HashMap<String, Arc<Tokenizer>>>,
}

fn unsupported(why: &str) -> Error {
    Error::new(Code::Unsupported, why)
}

/// The instructions, the exchanges before, and the question
fn laid_out(messages: &[Message]) -> Result<(String, Vec<Turn>, String), Error> {
    let mut about = Vec::new();
    let mut said: Vec<(Role, String)> = Vec::new();
    for m in messages {
        match (m.role, said.last_mut()) {
            (Role::System, None) => about.push(m.content.clone()),
            (Role::System, Some(_)) => {
                return Err(unsupported("system messages must come first"));
            }
            (role, Some((last, text))) if *last == role => {
                text.push_str("\n\n");
                text.push_str(&m.content);
            }
            (role, _) => said.push((role, m.content.clone())),
        }
    }
    let Some((Role::User, question)) = said.pop() else {
        return Err(unsupported("the last message must be from the user"));
    };
    if said.first().is_some_and(|(role, _)| *role != Role::User) {
        return Err(unsupported("the first message must be from the user"));
    }
    // From here on user and assistant take turns.
    let mut turns = Vec::new();
    let mut said = said.into_iter();
    while let (Some((_, question)), Some((_, answer))) = (said.next(), said.next()) {
        turns.push(Turn { question, answer });
    }
    Ok((about.join("\n\n"), turns, question))
}

impl Local {
    /// `worker/NAME@vN` or `local/MODEL@v1`
    fn which(&self, revision: &str) -> Result<Which> {
        let (name, version) = revision.rsplit_once("@v").context("no version")?;
        match name.split_once('/') {
            Some(("worker", w)) => Ok(self.mind.worker(w, Some(version.parse()?))?.0),
            Some(("local", m)) => Ok(Which {
                model: m.into(),
                adapter: None,
            }),
            _ => anyhow::bail!("there is no model {name}"),
        }
    }

    fn tokens(&self, revision: &str, messages: &[Message]) -> Result<u64> {
        let model = self.which(revision)?.model;
        let known = {
            let words = self.words.lock().unwrap_or_else(PoisonError::into_inner);
            words.get(&model).cloned()
        };
        let t = match known {
            Some(t) => t,
            None => {
                let file = self.mind.store.path(&model)?.join("tokenizer.json");
                let t = Arc::new(Tokenizer::load(&file)?);
                let mut words = self.words.lock().unwrap_or_else(PoisonError::into_inner);
                words.insert(model, t.clone());
                t
            }
        };
        let (about, turns, question) = laid_out(messages)?;
        Ok(
            conversation_tokens(&t, &about, &turns, &question, usize::MAX)?
                .0
                .len() as u64,
        )
    }
}

impl Models for Local {
    fn list(&self, _: &str) -> Result<Vec<Model>, Error> {
        let mut installed = self.mind.store.list()?;
        installed.retain(|m| crate::media::chats(&m.name));
        let make = |name: String, version: i64, licence: &str| Model {
            name,
            version: u32::try_from(version).unwrap_or(0),
            created: 0,
            place: Place::ThisComputer,
            region: "local".into(),
            licence: licence.into(),
            licensed: true,
            context: CONTEXT as u64,
            max_output: MOST_ANSWER,
            capabilities: vec!["chat".into()],
            input_price: 0,
            output_price: 0,
            healthy: true,
            sponsored: true,
            quality: BTreeMap::new(),
            reliability: None,
            latency_ms: None,
        };
        let mut all = Vec::new();
        for w in Workers::open(&self.mind.home)?.names()? {
            // One worker with a problem does not hide the others.
            let Ok((which, version)) = self.mind.worker(&w, None) else {
                continue;
            };
            if let Some(m) = installed.iter().find(|m| m.name == which.model) {
                all.push(make(format!("worker/{w}"), version, &m.license));
            }
        }
        all.extend(
            installed
                .iter()
                .map(|m| make(format!("local/{}", m.name), 1, &m.license)),
        );
        Ok(all)
    }

    fn run(
        &self,
        call: &Call,
        cancel: &AtomicBool,
        part: &mut dyn FnMut(&str),
    ) -> Result<Done, Error> {
        let which = self.which(&call.model)?;
        let (about, turns, question) = laid_out(&call.messages)?;
        let input = self.tokens(&call.model, &call.messages)?;
        if input + call.max_tokens > CONTEXT as u64 {
            return Err(Error::new(
                Code::TooLarge,
                format!(
                    "{input} tokens and an answer of {} do not fit",
                    call.max_tokens
                ),
            ));
        }
        let q = Question {
            about: &about,
            turns: &turns,
            question: &question,
            max_tokens: call.max_tokens as usize,
            sampling: SamplerConfig {
                temperature: call.temperature.unwrap_or(0.7) as f32,
                top_p: call.top_p.unwrap_or(0.8) as f32,
                top_k: 20,
                seed: call.seed.unwrap_or(0),
            },
        };
        let stop = || cancel.load(Ordering::Relaxed);
        let Some(a) = self.mind.answer(&which, &q, &stop, part)? else {
            return Ok(Done {
                input: 0,
                output: 0,
                end: End::Cancelled,
            });
        };
        Ok(Done {
            input: a.prompt_tokens as u64,
            output: a.output_tokens as u64,
            end: match a.finish {
                "stop" => End::Stop,
                "length" => End::Length,
                _ => End::Cancelled,
            },
        })
    }

    fn count(&self, model: &str, messages: &[Message]) -> Option<u64> {
        self.tokens(model, messages).ok()
    }
}

/// Your own computer costs nothing, so there is nothing to count.
struct Free;

impl Billing for Free {
    fn reserve(&self, r: &Reserve) -> Result<String, Error> {
        if r.units != 0 {
            return Err(Error::new(Code::NotSetUp, "paid models are not set up"));
        }
        Ok(format!("free-{}", r.run))
    }

    fn settle(&self, reservation: &str, _: &Used, _: i64) -> Result<Settled, Error> {
        Ok(Settled {
            receipt: reservation.into(),
            paid: 0,
        })
    }

    fn cancel(&self, _: &str, _: i64) -> Result<(), Error> {
        Ok(())
    }

    fn pass(&self, _: &str, _: i64) -> Result<Pass, Error> {
        Err(free())
    }

    fn usage(&self, _: &str, _: i64) -> Result<Usage, Error> {
        Err(free())
    }

    fn receipts(&self, _: &str, _: Option<&str>, _: u32) -> Result<Vec<Receipt>, Error> {
        Err(free())
    }
}

fn free() -> Error {
    Error::new(
        Code::NotSetUp,
        "models on this computer are free, so there is no pass and no bill",
    )
}

fn open(home: &Path, device: Device) -> Result<Arc<Gateway>> {
    let local = Local {
        mind: Mind::new(home, device),
        words: Mutex::default(),
    };
    Ok(Gateway::open(
        home,
        Arc::new(local),
        Arc::new(Free),
        Limits::default(),
    )?)
}

pub fn run(home: &Path, c: Api, as_json: bool) -> Result<()> {
    match c {
        Api::Serve { port, device } => {
            let server = http::Server::start(
                open(home, device)?,
                http::Config {
                    addr: ([127, 0, 0, 1], port).into(),
                    ..Default::default()
                },
            )?;
            eprintln!(
                "answering at http://{}/v1 for programs on this computer; Ctrl-C ends it",
                server.addr()
            );
            loop {
                std::thread::park();
            }
        }
        Api::Mcp { device } => {
            let key = std::env::var("LANGRAD_KEY")
                .context("put a key from `langrad api key` into the variable LANGRAD_KEY")?;
            let (input, output) = (std::io::stdin().lock(), std::io::stdout().lock());
            mcp::serve(&open(home, device)?, key.trim(), input, output)?;
        }
        Api::Key {
            name,
            days,
            per_minute,
        } => {
            let now = learn::now()?;
            let (key, secret) = Store::open(home)?.create_key(
                &NewKey {
                    account: ACCOUNT.into(),
                    project: PROJECT.into(),
                    name,
                    scopes: vec![Scope::Models, Scope::Run],
                    place: Place::ThisComputer,
                    expires: now + days * 86_400,
                    most_units: None,
                    most_paid: 0,
                    per_minute,
                },
                now,
            )?;
            if as_json {
                println!("{}", json!({"key": key, "secret": secret.0}));
            } else {
                println!("{}", secret.0);
                eprintln!(
                    "Shown only now. Whoever has it can use your workers from this computer.\n\
                     To stop it: langrad api revoke {}",
                    key.id
                );
            }
        }
        Api::Keys => {
            let keys = Store::open(home)?.keys(ACCOUNT)?;
            if as_json {
                println!("{}", serde_json::to_string(&keys)?);
                return Ok(());
            }
            let now = learn::now()?;
            for k in keys {
                let state = match (k.revoked, k.expires > now) {
                    (Some(_), _) => "revoked".into(),
                    (_, false) => "expired".into(),
                    _ => format!("works for {} more days", (k.expires - now) / 86_400),
                };
                println!("{}\t{}\t{state}", k.id, k.name);
            }
        }
        Api::Revoke { id } => {
            let k = Store::open(home)?.revoke_key(ACCOUNT, &id, learn::now()?)?;
            if as_json {
                println!("{}", serde_json::to_string(&k)?);
            } else {
                println!("{} no longer works", k.name);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(role: Role, content: &str) -> Message {
        Message {
            role,
            content: content.into(),
        }
    }

    #[test]
    fn messages_become_a_conversation() {
        use Role::*;
        let (about, turns, question) = laid_out(&[
            m(System, "Be short."),
            m(User, "a"),
            m(User, "b"),
            m(Assistant, "c"),
            m(User, "d"),
        ])
        .unwrap();
        assert_eq!((&*about, &*question), ("Be short.", "d"));
        assert_eq!((&*turns[0].question, &*turns[0].answer), ("a\n\nb", "c"));
        for bad in [
            vec![],
            vec![m(System, "a")],
            vec![m(User, "a"), m(Assistant, "b")],
            vec![m(Assistant, "a"), m(User, "b")],
            vec![m(User, "a"), m(System, "b"), m(User, "c")],
        ] {
            assert_eq!(laid_out(&bad).unwrap_err().code, Code::Unsupported);
        }
    }
}

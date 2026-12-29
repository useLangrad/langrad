//! The same runs and limits for programs that speak the Model Context
//! Protocol over stdin and stdout, revision 2025-11-25. One message per line,
//! answered in order.

use crate::{
    Chat, Code, Error, Funding, Gateway, Message, Result, Role, Scope, Who, chat::clip, http,
    random, route::AUTO,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    sync::Arc,
    time::{Duration, Instant},
};

pub const REVISION: &str = "2025-11-25";
/// For the few messages used here the older one is the same.
const REVISIONS: [&str; 2] = [REVISION, "2025-06-18"];
const MOST_LINE: u64 = 1 << 20;
const MOST_WAIT: u64 = 50;

const TOOLS: [(&str, Scope); 7] = [
    ("models.list", Scope::Models),
    ("worker.run", Scope::Run),
    ("run.status", Scope::Run),
    ("usage.get", Scope::Usage),
    ("training.status", Scope::Training),
    ("benchmark.get", Scope::Models),
    ("approval.request", Scope::Approval),
];

fn describe(name: &str) -> Value {
    let none = json!({"type": "object", "properties": {}, "additionalProperties": false});
    let (text, reads, input) = match name {
        "models.list" => ("List the models this key can use, with prices.", true, none),
        "worker.run" => (
            "Give a task to a model. This uses service units. Waits for the answer; if it takes \
             longer, read it later with run.status.",
            false,
            json!({"type": "object", "additionalProperties": false,
            "required": ["task", "idempotency_key"],
            "properties": {
                "task": {"type": "string", "description": "What to do, with everything needed to do it"},
                "idempotency_key": {"type": "string", "maxLength": 200, "description":
                    "A new name for each task. The same name again returns the first run and costs nothing."},
                "model": {"type": "string", "description": "An exact version, a name, or langrad/auto (default)"},
                "max_tokens": {"type": "integer", "minimum": 1},
                "paid_up_to_micro_usd": {"type": "integer", "minimum": 0, "description":
                    "Allow bought credits up to this many millionths of a dollar. Default 0: only included units."},
                "wait_seconds": {"type": "integer", "minimum": 0, "maximum": MOST_WAIT}
            }}),
        ),
        "run.status" => (
            "State, text, usage and receipt of one run.",
            true,
            json!({"type": "object", "additionalProperties": false, "required": ["run"],
                "properties": {"run": {"type": "string"}}}),
        ),
        "usage.get" => ("The pass of this account and what was used.", true, none),
        "training.status" => (
            "Trainings of this account and how far they are.",
            true,
            none,
        ),
        "benchmark.get" => (
            "Test results of one model, 0 to 10000 for each task.",
            true,
            json!({"type": "object", "additionalProperties": false, "required": ["model"],
                "properties": {"model": {"type": "string", "description": "An exact version, such as ann/rust@v3"}}}),
        ),
        _ => (
            "Ask the person to approve something. This only asks. The person decides in their own \
             window, and no tool can do it for them.",
            false,
            json!({"type": "object", "additionalProperties": false,
            "required": ["action", "target", "content"],
            "properties": {
                "action": {"type": "string", "enum": policy::Action::ALL.into_iter()
                    .filter(|a| a.needs_approval()).map(|a| a.name()).collect::<Vec<_>>()},
                "target": {"type": "string", "maxLength": 200, "description": "Who or what it concerns"},
                "content": {"type": "string", "description": "Exactly what will be sent, changed or paid"}
            }}),
        ),
    };
    json!({
        "name": name,
        "description": text,
        "inputSchema": input,
        "annotations": {"readOnlyHint": reads, "destructiveHint": false, "idempotentHint": true},
    })
}

fn arguments<T: DeserializeOwned>(v: &Value) -> Result<T> {
    serde_json::from_value(v.clone()).map_err(|e| Error::new(Code::Invalid, clip(&e.to_string())))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Work {
    task: String,
    idempotency_key: String,
    model: Option<String>,
    max_tokens: Option<u64>,
    #[serde(default)]
    paid_up_to_micro_usd: i64,
    wait_seconds: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OneRun {
    run: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OneModel {
    model: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Question {
    action: String,
    target: String,
    content: String,
}

struct Session<'a> {
    gateway: &'a Arc<Gateway>,
    secret: &'a str,
    ready: bool,
}

/// Answer until the input ends. The key is checked again for every message,
/// so a revoked key stops working in the middle of a session.
pub fn serve(
    gateway: &Arc<Gateway>,
    secret: &str,
    mut input: impl BufRead,
    mut output: impl Write,
) -> io::Result<()> {
    gateway.keep_ticking();
    let mut session = Session {
        gateway,
        secret,
        ready: false,
    };
    loop {
        let mut line = Vec::new();
        if (&mut input).take(MOST_LINE).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let answer = if line.len() as u64 == MOST_LINE && line.last() != Some(&b'\n') {
            skip_line(&mut input)?;
            Some(failure(Value::Null, -32600, "the message is too long"))
        } else if line.iter().all(u8::is_ascii_whitespace) {
            None
        } else {
            session.answer(&line)
        };
        if let Some(a) = answer {
            writeln!(output, "{a}")?;
            output.flush()?;
        }
    }
}

fn skip_line(input: &mut impl BufRead) -> io::Result<()> {
    loop {
        let buf = input.fill_buf()?;
        let (n, end) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buf.len(), buf.is_empty()),
        };
        input.consume(n);
        if end {
            return Ok(());
        }
    }
}

fn failure(id: Value, code: i64, text: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": text}})
}

impl Session<'_> {
    fn answer(&mut self, line: &[u8]) -> Option<Value> {
        let Ok(message) = serde_json::from_slice::<Value>(line) else {
            return Some(failure(Value::Null, -32700, "this is not valid JSON"));
        };
        let id = message.get("id").cloned();
        let method = message.get("method").and_then(Value::as_str);
        let fits = message["jsonrpc"] == "2.0"
            && id
                .as_ref()
                .is_none_or(|i| i.is_string() || i.is_i64() || i.is_u64());
        let Some(method) = method.filter(|_| fits) else {
            // An answer to a question that was never asked needs no reply.
            if fits && (message.get("result").is_some() || message.get("error").is_some()) {
                return None;
            }
            return Some(failure(
                Value::Null,
                -32600,
                "send one JSON-RPC 2.0 request per line",
            ));
        };
        // Without an id nobody waits for an answer, and nothing is done.
        let id = id?;
        Some(match self.call(method, &message["params"]) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, text)) => failure(id, code, &text),
        })
    }

    fn enter(&self, scope: Option<Scope>) -> Result<Who> {
        self.gateway.store.enter(self.secret, scope, learn::now()?)
    }

    fn call(&mut self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        let no_entry = |e: Error| (-32001, e.text);
        match method {
            "ping" => Ok(json!({})),
            "initialize" => {
                let asked = params["protocolVersion"]
                    .as_str()
                    .ok_or((-32602, "protocolVersion is missing".to_string()))?;
                self.enter(None).map_err(no_entry)?;
                self.ready = true;
                let revision = REVISIONS.into_iter().find(|r| *r == asked);
                Ok(json!({
                    "protocolVersion": revision.unwrap_or(REVISION),
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "langrad", "version": env!("CARGO_PKG_VERSION")},
                }))
            }
            _ if !self.ready => Err((-32002, "send initialize first".into())),
            "tools/list" => {
                let who = self.enter(None).map_err(no_entry)?;
                let tools: Vec<_> = TOOLS
                    .iter()
                    .filter(|(_, s)| who.scopes.contains(s))
                    .map(|(name, _)| describe(name))
                    .collect();
                Ok(json!({"tools": tools}))
            }
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or("");
                let Some((name, scope)) = TOOLS.iter().find(|t| t.0 == name) else {
                    return Err((-32602, format!("there is no tool \"{}\"", clip(name))));
                };
                let given = match &params["arguments"] {
                    Value::Null => json!({}),
                    other => other.clone(),
                };
                let result = self
                    .enter(Some(*scope))
                    .and_then(|w| self.tool(&w, name, &given));
                let (value, failed) = match result {
                    Ok(v) => (v, false),
                    Err(e) => (e.json(&random::<8>("req_").unwrap_or_default()), true),
                };
                Ok(json!({
                    "content": [{"type": "text", "text": value.to_string()}],
                    "structuredContent": value,
                    "isError": failed,
                }))
            }
            _ => Err((-32601, format!("there is no method \"{}\"", clip(method)))),
        }
    }

    fn tool(&self, who: &Who, name: &str, given: &Value) -> Result<Value> {
        let g = self.gateway;
        let now = learn::now()?;
        match name {
            "models.list" => {
                arguments::<Nothing>(given)?;
                http::models(g, who)
            }
            "worker.run" => {
                let w: Work = arguments(given)?;
                let chat = Chat {
                    model: w.model.unwrap_or(AUTO.into()),
                    messages: vec![Message {
                        role: Role::User,
                        content: w.task,
                    }],
                    max_tokens: w.max_tokens,
                    ..Chat::default()
                };
                let funding = match w.paid_up_to_micro_usd {
                    0 => Funding::IncludedOnly,
                    most => Funding::PaidUpTo(most),
                };
                let s = g.start(
                    who,
                    "worker.run",
                    Some(&w.idempotency_key),
                    &chat,
                    funding,
                    now,
                )?;
                let wait = Duration::from_secs(w.wait_seconds.unwrap_or(20).min(MOST_WAIT));
                let since = Instant::now();
                if !wait.is_zero() {
                    // An answer that is no longer kept still has a status.
                    let _ = g.follow(who, &s.run, 0, &mut |_| since.elapsed() < wait);
                }
                self.status(who, &s.run)
            }
            "run.status" => {
                let r: OneRun = arguments(given)?;
                self.status(who, &r.run)
            }
            "usage.get" => {
                arguments::<Nothing>(given)?;
                Ok(json!({
                    "pass": g.billing.pass(&who.account, now)?,
                    "usage": g.billing.usage(&who.account, now)?,
                }))
            }
            "training.status" => {
                arguments::<Nothing>(given)?;
                Ok(json!({"trainings": g.models.training(&who.account)?}))
            }
            "benchmark.get" => {
                let m: OneModel = arguments(given)?;
                let all = g.models(who)?;
                let found = all.iter().find(|x| x.revision() == m.model);
                let found = found
                    .ok_or_else(|| Error::new(Code::Missing, "there is no such model version"))?;
                Ok(json!({
                    "model": found.revision(),
                    "results": found.quality,
                    "reliability": found.reliability,
                    "latency_ms": found.latency_ms,
                }))
            }
            "approval.request" => {
                let q: Question = arguments(given)?;
                let a = g
                    .store
                    .request_approval(who, &q.action, &q.target, &q.content, now)?;
                Ok(json!({
                    "id": a.id,
                    "state": a.state,
                    "until": a.until,
                    "note": "The person has to decide in their own window. Do not go on as if they had said yes.",
                }))
            }
            _ => Err(Error::new(Code::Missing, "there is no such tool")),
        }
    }

    fn status(&self, who: &Who, run: &str) -> Result<Value> {
        let mut v = json!(self.gateway.run(who, run)?);
        v["text"] = json!(self.gateway.text(who, run)?);
        Ok(v)
    }
}

//! The part of the OpenAI chat format that is understood. Everything else is
//! refused by name, so that nobody believes a setting had an effect.

use crate::{Code, Error, Place, Result, Run};
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};

const FIELDS: [&str; 9] = [
    "model",
    "messages",
    "max_tokens",
    "temperature",
    "top_p",
    "seed",
    "stream",
    "stream_options",
    "langrad",
];
const MOST_MESSAGES: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub role: Role,
    #[serde(deserialize_with = "text")]
    pub content: String,
}

/// Conditions for choosing a model, in the field `langrad`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Wishes {
    /// Only narrower than the key allows has an effect
    pub place: Option<Place>,
    pub regions: Vec<String>,
    pub capabilities: Vec<String>,
    pub max_units: Option<i64>,
    /// Whether another model may answer if the named one cannot
    pub allow_fallback: bool,
    /// Which test results count, `general` if empty
    pub task: Option<String>,
    pub min_quality: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamOptions {
    #[serde(default)]
    pub include_usage: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chat {
    pub model: String,
    pub messages: Vec<Message>,
    #[serde(default)]
    pub max_tokens: Option<u64>,
    #[serde(default)]
    pub temperature: Option<f64>,
    #[serde(default)]
    pub top_p: Option<f64>,
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(default)]
    pub stream: bool,
    #[serde(default)]
    pub stream_options: StreamOptions,
    #[serde(default)]
    pub langrad: Wishes,
}

/// A text, or a list of parts that are all text
fn text<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Part {
        r#type: String,
        text: String,
    }
    match Value::deserialize(d)? {
        Value::String(s) => Ok(s),
        list @ Value::Array(_) => {
            let parts: Vec<Part> = serde_json::from_value(list)
                .map_err(|_| de::Error::custom("only text parts are supported in content"))?;
            if parts.iter().any(|p| p.r#type != "text") {
                return Err(de::Error::custom(
                    "only text parts are supported in content",
                ));
            }
            Ok(parts.into_iter().map(|p| p.text).collect())
        }
        _ => Err(de::Error::custom("content must be a text")),
    }
}

fn invalid(text: impl Into<String>) -> Error {
    Error::new(Code::Invalid, text)
}

/// At most this much of something the caller sent goes into an error.
pub(crate) fn clip(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

pub fn parse(body: &[u8]) -> Result<Chat> {
    let v: Value = serde_json::from_slice(body).map_err(|e| {
        invalid(format!(
            "the body is not valid JSON: {}",
            clip(&e.to_string())
        ))
    })?;
    let Value::Object(mut o) = v else {
        return Err(invalid("the body must be a JSON object"));
    };
    // Clients send null, and n = 1, for "not set".
    o.retain(|k, v| !(v.is_null() || k == "n" && *v == 1));
    if let Some(most) = o.remove("max_completion_tokens")
        && o.insert("max_tokens".into(), most).is_some()
    {
        return Err(invalid(
            "send max_tokens or max_completion_tokens, not both",
        ));
    }
    if let Some(k) = o.keys().find(|k| !FIELDS.contains(&k.as_str())) {
        return Err(Error::new(
            Code::Unsupported,
            format!("the field \"{}\" is not supported; leave it out", clip(k)),
        ));
    }
    let chat: Chat =
        serde_json::from_value(Value::Object(o)).map_err(|e| invalid(clip(&e.to_string())))?;
    chat.check()?;
    Ok(chat)
}

impl Chat {
    pub fn check(&self) -> Result<()> {
        let bad = |t| Err(invalid(t));
        if self.model.is_empty() || self.model.len() > 120 {
            return bad("name a model, or langrad/auto");
        }
        if self.messages.len() > MOST_MESSAGES {
            return bad("too many messages");
        }
        if !self
            .messages
            .iter()
            .any(|m| m.role == Role::User && !m.content.trim().is_empty())
        {
            return bad("messages need at least one with the role user and some text");
        }
        if self.max_tokens == Some(0) {
            return bad("max_tokens must be above zero");
        }
        if self.temperature.is_some_and(|t| !(0.0..=2.0).contains(&t)) {
            return bad("temperature must be from 0 to 2");
        }
        if self.top_p.is_some_and(|p| !(p > 0.0 && p <= 1.0)) {
            return bad("top_p must be above 0 and at most 1");
        }
        if self.langrad.max_units.is_some_and(|u| u < 0) {
            return bad("max_units cannot be below zero");
        }
        Ok(())
    }

    /// No text of n bytes has more than n tokens. The rest is room for the
    /// marks around each message.
    pub(crate) fn most_input(&self) -> u64 {
        self.messages
            .iter()
            .map(|m| m.content.len() as u64 + 16)
            .sum::<u64>()
            + 16
    }
}

fn usage(run: &Run) -> Value {
    json!({
        "prompt_tokens": run.input_tokens,
        "completion_tokens": run.output_tokens,
        "total_tokens": run.input_tokens + run.output_tokens,
    })
}

pub(crate) fn whole(run: &Run, text: &str) -> Value {
    json!({
        "id": run.id,
        "object": "chat.completion",
        "created": run.created,
        "model": run.model,
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": text},
            "finish_reason": run.finish,
        }],
        "usage": usage(run),
        "langrad": {
            "units": run.units,
            "paid_micro_usd": run.paid_micro_usd,
            "receipt": run.receipt,
            "choice": run.choice,
        },
    })
}

fn chunk(run: &Run, choices: Value) -> Value {
    json!({
        "id": run.id,
        "object": "chat.completion.chunk",
        "created": run.created,
        "model": run.model,
        "choices": choices,
    })
}

pub(crate) fn piece(run: &Run, delta: Value, finish: Option<&str>) -> Value {
    chunk(
        run,
        json!([{"index": 0, "delta": delta, "finish_reason": finish}]),
    )
}

pub(crate) fn last_usage(run: &Run) -> Value {
    let mut v = chunk(run, json!([]));
    v["usage"] = usage(run);
    v
}

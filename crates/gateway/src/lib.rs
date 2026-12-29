//! One API for many models: keys, choosing a model, running it and paying for
//! it once. The models and the money are behind two traits, [`Models`] and
//! [`Billing`]. Amounts are whole service units and millionths of a dollar.

pub mod chat;
pub mod http;
pub mod keys;
pub mod mcp;
pub mod route;
pub mod runs;

pub use chat::{Chat, Message, Role, Wishes};
pub use keys::{Key, NewKey, Scope, Store, Who};
pub use route::{Choice, Model, Place};
pub use runs::{Event, Gateway, Limits, Run, Started};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fmt, sync::atomic::AtomicBool};

/// Fixed words that programs can act on
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Invalid,
    Unsupported,
    Unauthorized,
    Forbidden,
    Missing,
    WrongMethod,
    TooSlow,
    Conflict,
    Cancelled,
    TooLarge,
    NoModel,
    Limit,
    Busy,
    Unavailable,
    NotSetUp,
    Internal,
}

impl Code {
    pub fn status(self) -> u16 {
        match self {
            Self::Invalid => 400,
            Self::Unauthorized => 401,
            Self::Limit => 402,
            Self::Forbidden => 403,
            Self::Missing => 404,
            Self::WrongMethod => 405,
            Self::TooSlow => 408,
            Self::Conflict | Self::Cancelled => 409,
            Self::TooLarge => 413,
            Self::Unsupported | Self::NoModel => 422,
            Self::Busy => 429,
            Self::Internal => 500,
            Self::Unavailable | Self::NotSetUp => 503,
        }
    }

    pub fn retryable(self) -> bool {
        matches!(self, Self::Busy | Self::Unavailable | Self::TooSlow)
    }

    fn next(self) -> &'static str {
        match self {
            Self::Invalid | Self::Unsupported | Self::WrongMethod => "change the request",
            Self::Unauthorized => "use a valid key",
            Self::Forbidden => "use a key that allows this",
            Self::Missing => "check the name or the id",
            Self::TooSlow => "send the request again, faster",
            Self::Conflict => "read the message, then use a new Idempotency-Key",
            Self::Cancelled => "start a new run if you still need it",
            Self::TooLarge => "send less",
            Self::NoModel => "relax one of the conditions or choose another model",
            Self::Limit => "wait for the next allowance or allow paid use up to a limit",
            Self::Busy | Self::Unavailable => "wait, then repeat with the same Idempotency-Key",
            Self::NotSetUp => "ask the operator to set this up",
            Self::Internal => "repeat with the same Idempotency-Key, or look the run up first",
        }
    }
}

/// An answer of "no" that is safe to show to whoever asked
#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub code: Code,
    pub text: String,
    /// When it is worth trying again, in seconds since 1970
    pub reset: Option<i64>,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn new(code: Code, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
            reset: None,
        }
    }

    /// Whether it is sure that nothing happened. After the others the answer
    /// may have been lost on the way.
    fn certain(&self) -> bool {
        !matches!(
            self.code,
            Code::Internal | Code::Unavailable | Code::TooSlow
        )
    }

    pub fn json(&self, request: &str) -> Value {
        json!({"error": {
            "code": self.code,
            "type": self.code,
            "message": self.text,
            "request_id": request,
            "retryable": self.code.retryable(),
            "next": self.code.next(),
            "reset_at": self.reset,
        }})
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Error {}

/// The cause goes to the operator, not to the caller.
fn internal(cause: impl fmt::Display) -> Error {
    eprintln!("gateway: {cause}");
    Error::new(Code::Internal, "something went wrong inside the gateway")
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        internal(e)
    }
}

impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        internal(format!("{e:#}"))
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        internal(e)
    }
}

/// What a model gets to see. It never learns who asks or with which key.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub run: String,
    /// An exact version, such as `ann/rust@v3`
    pub model: String,
    pub messages: Vec<Message>,
    pub max_tokens: u64,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub seed: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Stop,
    /// `max_tokens` was reached
    Length,
    Cancelled,
}

/// What was measured
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Done {
    pub input: u64,
    pub output: u64,
    pub end: End,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Training {
    pub id: String,
    pub model: String,
    pub state: String,
    pub step: u64,
    pub steps: u64,
}

pub trait Models: Send + Sync {
    /// Every version this account may see, usable now or not
    fn list(&self, account: &str) -> Result<Vec<Model>>;

    /// Give each piece of text to `part` as it comes. Stop soon after `cancel`
    /// becomes true and report what was used until then. An error means that
    /// nothing is charged.
    fn run(&self, call: &Call, cancel: &AtomicBool, part: &mut dyn FnMut(&str)) -> Result<Done>;

    /// Input tokens of these messages. Without it the most that the bytes can
    /// be is reserved.
    fn count(&self, _model: &str, _messages: &[Message]) -> Option<u64> {
        None
    }

    fn training(&self, _account: &str) -> Result<Vec<Training>> {
        Err(Error::new(Code::NotSetUp, "training status is not set up"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Funding {
    /// Only what the pass includes, never bought credits
    IncludedOnly,
    /// Bought credits as well, up to this many millionths of a dollar
    PaidUpTo(i64),
}

impl Funding {
    fn paid(self) -> i64 {
        match self {
            Self::IncludedOnly => 0,
            Self::PaidUpTo(most) => most,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reserve {
    pub run: String,
    pub account: String,
    pub project: String,
    pub model: String,
    /// The most this run can use. Zero for a model without a price.
    pub units: i64,
    pub funding: Funding,
    pub now: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Used {
    pub units: i64,
    pub input: u64,
    pub output: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settled {
    pub receipt: String,
    /// Taken from bought credits, in millionths of a dollar
    pub paid: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pass {
    pub level: String,
    pub units: i64,
    pub left: i64,
    pub reserved: i64,
    pub used: i64,
    /// When unused units end
    pub until: i64,
    /// Bought credits, in millionths of a dollar
    pub bought: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelUse {
    pub model: String,
    pub requests: i64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub units: i64,
    pub paid_micro_usd: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Usage {
    pub from: i64,
    pub until: i64,
    pub models: Vec<ModelUse>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub id: String,
    pub run: String,
    pub model: String,
    /// `included` or `paid`
    pub funding: String,
    pub units_reserved: i64,
    pub units_used: i64,
    pub paid_micro_usd: i64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub at: i64,
}

/// Every call may come again after a crash or a lost answer.
pub trait Billing: Send + Sync {
    /// Put the maximum aside and return the id of the reservation. The same
    /// `run` again returns the same id and reserves nothing more, also when
    /// the allowance is used up by then. [`Code::Internal`],
    /// [`Code::Unavailable`] and [`Code::TooSlow`] mean that the outcome is
    /// not known; any other error means that nothing was reserved.
    fn reserve(&self, r: &Reserve) -> Result<String>;
    /// Charge what was used, release the rest. Again: the first receipt.
    fn settle(&self, reservation: &str, used: &Used, now: i64) -> Result<Settled>;
    /// Release everything. Again: nothing happens.
    fn cancel(&self, reservation: &str, now: i64) -> Result<()>;
    fn pass(&self, account: &str, now: i64) -> Result<Pass>;
    fn usage(&self, account: &str, now: i64) -> Result<Usage>;
    /// Newest first, those that follow the receipt `after`
    fn receipts(&self, account: &str, after: Option<&str>, most: u32) -> Result<Vec<Receipt>>;
}

fn random<const N: usize>(prefix: &str) -> Result<String> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|e| internal(format!("no random numbers: {e}")))?;
    Ok(prefix.to_string() + &hex(&b))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn digest(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

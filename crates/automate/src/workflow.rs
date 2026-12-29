//! What a workflow is made of. It is only data: there is no code in it, and
//! nothing in it can approve anything.

use crate::schedule::{MOST_LATE, Schedule};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Component, Path};

pub const BIGGEST_TEXT: usize = 64 << 10;
/// After the fields are filled in
const BIGGEST_FILLED: usize = 256 << 10;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub name: String,
    pub trigger: Trigger,
    /// All of them must be met.
    #[serde(default)]
    pub conditions: Vec<Condition>,
    pub actions: Vec<Action>,
    #[serde(default)]
    pub missed: Missed,
    #[serde(default)]
    pub retry: Retry,
    /// Longest time for one attempt
    #[serde(default = "ten_minutes")]
    pub most_seconds: i64,
    /// How long a proposal waits for an answer and may then be carried out
    #[serde(default = "one_day")]
    pub approval_seconds: i64,
}

fn ten_minutes() -> i64 {
    600
}

fn one_day() -> i64 {
    24 * 60 * 60
}

/// A workflow can always be started by hand too.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    Manual,
    Schedule(Schedule),
    Webhook,
}

/// What to do with occurrences that came while no program was running. One
/// that is less than five minutes late is not missed.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Missed {
    /// Leave them out
    Skip,
    /// Run only the last one
    #[default]
    Last,
    /// Run the last so many, at most 24
    Most(usize),
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Retry {
    /// With the first one, 1 to 5
    pub attempts: i64,
    /// Before the second attempt; doubled each time, at most a day
    pub wait_seconds: i64,
}

impl Default for Retry {
    fn default() -> Self {
        Self {
            attempts: 3,
            wait_seconds: 60,
        }
    }
}

impl Retry {
    /// How long to wait after so many attempts, if another may follow.
    pub fn wait(&self, attempts: i64) -> Option<i64> {
        let doubled = self.wait_seconds << (attempts - 1).clamp(0, 16);
        (attempts < self.attempts).then(|| doubled.min(one_day()))
    }
}

/// Compares one field of what started the workflow. `order.items.0` looks
/// into nested data. A field that is not there meets only `missing`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub field: String,
    pub is: Compare,
    #[serde(default)]
    pub value: Value,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Compare {
    Equal,
    NotEqual,
    /// Text in a text, or an item in a list
    Contains,
    StartsWith,
    LessThan,
    MoreThan,
    Present,
    Missing,
}

/// Texts may hold `{{field}}`, which is replaced by that field of what
/// started the workflow, and `{{answer}}`, the last answer of a worker.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    /// Write a line into the history of the workflow
    Note { text: String },
    /// Ask a worker on this computer
    AskWorker {
        worker: String,
        #[serde(default)]
        version: Option<i64>,
        question: String,
    },
    /// Write a file in the folder of this workflow, replacing an older one
    WriteFile { path: String, text: String },
    /// Send a message. Always waits for approval.
    Send {
        connector: String,
        to: String,
        text: String,
    },
    /// Write a file anywhere else. Always waits for approval.
    WriteOutside { path: String, text: String },
}

fn words(what: &str, text: &str, most: usize) -> Result<()> {
    ensure!(!text.trim().is_empty(), "{what} is empty");
    ensure!(text.len() <= most, "{what} is too long");
    Ok(())
}

pub fn check_name(what: &str, name: &str) -> Result<()> {
    words(what, name, 100)?;
    ensure!(
        !name.chars().any(char::is_control),
        "{what} has characters that cannot be shown"
    );
    Ok(())
}

/// Only plain names below the folder, none of them hidden.
fn check_inside(path: &str) -> Result<()> {
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && !part.ends_with(['.', ' '])
            && !part.contains(['\\', ':'])
            && !part.chars().any(char::is_control)
    };
    ensure!(
        path.len() <= 200 && path.split('/').count() <= 6 && path.split('/').all(plain),
        "{path:?} is not a file in the folder of the workflow; write it as in reports/today.txt"
    );
    Ok(())
}

fn check_outside(path: &str) -> Result<()> {
    let p = Path::new(path);
    let plain = p
        .components()
        .all(|c| !matches!(c, Component::ParentDir | Component::CurDir));
    ensure!(
        path.len() <= 1000
            && p.is_absolute()
            && plain
            && p.file_name().is_some()
            && !path.ends_with('/')
            && !path.chars().any(char::is_control),
        "{path:?} is not a full path to a file"
    );
    Ok(())
}

impl Workflow {
    pub fn check(&self) -> Result<()> {
        check_name("the name of the workflow", &self.name)?;
        ensure!(
            (1..=20).contains(&self.actions.len()),
            "a workflow has 1 to 20 actions"
        );
        ensure!(self.conditions.len() <= 20, "at most 20 conditions");
        ensure!(
            (1..=3600).contains(&self.most_seconds),
            "a run may take from 1 second to an hour"
        );
        ensure!(
            (60..=7 * one_day()).contains(&self.approval_seconds),
            "a proposal may wait from a minute to 7 days"
        );
        ensure!(
            (1..=5).contains(&self.retry.attempts)
                && (10..=one_day()).contains(&self.retry.wait_seconds),
            "choose 1 to 5 attempts, and 10 seconds to a day between them"
        );
        if let Missed::Most(n) = self.missed {
            ensure!(
                (1..=MOST_LATE).contains(&n),
                "at most {MOST_LATE} missed runs can be caught up on"
            );
        }
        if let Trigger::Schedule(s) = &self.trigger {
            s.check()?;
        }
        for c in &self.conditions {
            c.check()?;
        }
        let mut answered = false;
        for a in &self.actions {
            a.check()?;
            ensure!(
                answered || !a.uses_answer()?,
                "{{{{answer}}}} is used before a worker is asked"
            );
            answered |= matches!(a, Action::AskWorker { .. });
        }
        Ok(())
    }

    pub fn connectors(&self) -> impl Iterator<Item = &str> {
        self.actions.iter().filter_map(|a| match a {
            Action::Send { connector, .. } => Some(connector.as_str()),
            _ => None,
        })
    }
}

impl Action {
    fn check(&self) -> Result<()> {
        match self {
            Self::Note { text } => words("the note", text, BIGGEST_TEXT),
            Self::AskWorker {
                worker,
                version,
                question,
            } => {
                check_name("the name of the worker", worker)?;
                ensure!(version.is_none_or(|v| v >= 0), "there is no such version");
                words("the question", question, BIGGEST_TEXT)
            }
            Self::WriteFile { path, text } => {
                check_inside(path)?;
                words("the text of the file", text, BIGGEST_TEXT)
            }
            Self::Send {
                connector,
                to,
                text,
            } => {
                check_name("the name of the connector", connector)?;
                check_name("the recipient", to)?;
                words("the message", text, BIGGEST_TEXT)
            }
            Self::WriteOutside { path, text } => {
                check_outside(path)?;
                words("the text of the file", text, BIGGEST_TEXT)
            }
        }?;
        self.uses_answer().map(|_| ())
    }

    fn uses_answer(&self) -> Result<bool> {
        let mut uses = false;
        fill(self.text(), |name| {
            uses |= name == "answer";
            Some(String::new())
        })?;
        Ok(uses)
    }

    /// The part in which fields are filled in. Paths and recipients are never
    /// filled in, so what arrives from outside cannot choose them.
    fn text(&self) -> &str {
        let (Self::Note { text }
        | Self::AskWorker { question: text, .. }
        | Self::WriteFile { text, .. }
        | Self::Send { text, .. }
        | Self::WriteOutside { text, .. }) = self;
        text
    }

    /// The same action with its fields filled in.
    pub fn filled(&self, input: &Value, answer: Option<&str>) -> Result<Self> {
        let mut filled = self.clone();
        let (Self::Note { text }
        | Self::AskWorker { question: text, .. }
        | Self::WriteFile { text, .. }
        | Self::Send { text, .. }
        | Self::WriteOutside { text, .. }) = &mut filled;
        *text = fill(text, |name| match name {
            "answer" => answer.map(str::to_string),
            _ => match field(input, name)? {
                Value::String(s) => Some(s.clone()),
                Value::Null => None,
                other => Some(other.to_string()),
            },
        })?;
        words(
            "a text with its fields filled in",
            filled.text(),
            BIGGEST_FILLED,
        )?;
        Ok(filled)
    }
}

/// Replaces each `{{name}}` once; what is put in is not looked at again.
fn fill(text: &str, mut find: impl FnMut(&str) -> Option<String>) -> Result<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("{{") {
        let (name, after) = after
            .split_once("}}")
            .context("there is a {{ without }} after it")?;
        let name = name.trim();
        ensure!(is_field(name), "{name:?} is not the name of a field");
        out += before;
        out += &find(name).with_context(|| format!("there is no {name} to fill in"))?;
        ensure!(
            out.len() <= BIGGEST_FILLED,
            "the text is too long with its fields filled in"
        );
        rest = after;
    }
    out += rest;
    Ok(out)
}

fn is_field(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.chars().any(|c| c.is_control() || "{}".contains(c))
        && name.split('.').all(|part| !part.is_empty())
}

fn field<'a>(input: &'a Value, name: &str) -> Option<&'a Value> {
    name.split('.').try_fold(input, |v, part| match v {
        Value::Object(o) => o.get(part),
        Value::Array(a) => a.get(part.parse::<usize>().ok()?),
        _ => None,
    })
}

/// Whole numbers exactly, others as floating point.
fn order(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    let whole = |v: &Value| {
        v.as_i64()
            .map(i128::from)
            .or_else(|| v.as_u64().map(i128::from))
    };
    match (whole(a), whole(b)) {
        (Some(a), Some(b)) => Some(a.cmp(&b)),
        _ => a.as_f64()?.partial_cmp(&b.as_f64()?),
    }
}

fn same(a: &Value, b: &Value) -> bool {
    a == b || order(a, b).is_some_and(|o| o.is_eq())
}

impl Condition {
    fn check(&self) -> Result<()> {
        ensure!(
            is_field(&self.field),
            "{:?} is not the name of a field",
            self.field
        );
        let fits = match self.is {
            Compare::Present | Compare::Missing => self.value.is_null(),
            Compare::StartsWith => self.value.is_string(),
            Compare::LessThan | Compare::MoreThan => self.value.is_number(),
            Compare::Equal | Compare::NotEqual | Compare::Contains => {
                !self.value.is_array() && !self.value.is_object()
            }
        };
        if !fits {
            bail!("the value for {} does not fit the comparison", self.field);
        }
        ensure!(
            self.value.as_str().is_none_or(|s| s.len() <= 1000),
            "the value for {} is too long",
            self.field
        );
        Ok(())
    }

    pub fn is_met(&self, input: &Value) -> bool {
        let Some(found) = field(input, &self.field) else {
            return self.is == Compare::Missing;
        };
        match self.is {
            Compare::Present => true,
            Compare::Missing => false,
            Compare::Equal => same(found, &self.value),
            Compare::NotEqual => !same(found, &self.value),
            Compare::Contains => match (found, &self.value) {
                (Value::String(s), Value::String(part)) => s.contains(part.as_str()),
                (Value::Array(all), one) => all.iter().any(|v| same(v, one)),
                _ => false,
            },
            Compare::StartsWith => match (found, &self.value) {
                (Value::String(s), Value::String(start)) => s.starts_with(start.as_str()),
                _ => false,
            },
            Compare::LessThan => order(found, &self.value).is_some_and(|o| o.is_lt()),
            Compare::MoreThan => order(found, &self.value).is_some_and(|o| o.is_gt()),
        }
    }
}

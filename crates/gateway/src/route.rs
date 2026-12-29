//! Which model answers. First everything that is not allowed is left out,
//! whatever its price; then the rest is put in a fixed order. The same input
//! always gives the same choice, and the reasons are kept.

use crate::{Code, Error, Funding, Result};
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, collections::BTreeMap};

pub const AUTO: &str = "langrad/auto";
/// Tokens of an answer when the caller does not say
const USUAL_OUTPUT: u64 = 1024;
/// 10000 is the best possible part or total
const FULL: i64 = 10_000;

/// Who can read what is sent, from the nearest to the farthest
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    ThisComputer,
    Langrad,
    /// Someone else's computer that sees the plain text
    OtherProvider,
}

impl Place {
    pub const ALL: [Self; 3] = [Self::ThisComputer, Self::Langrad, Self::OtherProvider];

    pub fn name(self) -> &'static str {
        match self {
            Self::ThisComputer => "this_computer",
            Self::Langrad => "langrad",
            Self::OtherProvider => "other_provider",
        }
    }
}

/// One exact version of a model
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Model {
    /// `creator/name`
    pub name: String,
    pub version: u32,
    pub created: i64,
    pub place: Place,
    pub region: String,
    pub licence: String,
    /// Whether the licence allows this account to use it
    pub licensed: bool,
    pub context: u64,
    pub max_output: u64,
    /// `chat` is needed for everything here
    pub capabilities: Vec<String>,
    /// Service units for 1000 tokens
    pub input_price: i64,
    pub output_price: i64,
    pub healthy: bool,
    /// Whether included units may pay for it
    pub sponsored: bool,
    /// Results of the same tests for all models: task to 0..=10000
    pub quality: BTreeMap<String, i64>,
    /// Finished runs of 10000
    pub reliability: Option<i64>,
    pub latency_ms: Option<i64>,
}

impl Model {
    pub fn revision(&self) -> String {
        format!("{}@v{}", self.name, self.version)
    }

    pub fn price(&self, input: u64, output: u64) -> i64 {
        price(self.input_price, self.output_price, input, output)
    }

    pub(crate) fn valid(&self) -> bool {
        self.name.split('/').count() == 2
            && self.name.len() <= 100
            && self.name.split('/').all(|p| {
                !p.is_empty()
                    && p.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            })
            && !self.name.starts_with("langrad/")
            && self.input_price >= 0
            && self.output_price >= 0
            && self.max_output > 0
    }
}

/// Service units, rounded up once
pub(crate) fn price(input_price: i64, output_price: i64, input: u64, output: u64) -> i64 {
    // No text is that long; it keeps the sum in range.
    let part = |n: u64, price: i64| n.min(1 << 40) as i128 * price as i128;
    let sum = part(input, input_price) + part(output, output_price);
    i64::try_from((sum + 999) / 1000).unwrap_or(i64::MAX)
}

pub struct Needs<'a> {
    pub place: Place,
    /// Empty: anywhere
    pub regions: &'a [String],
    pub capabilities: &'a [String],
    /// Most input tokens this can be for a model
    pub input: &'a dyn Fn(&Model) -> u64,
    pub output: Option<u64>,
    pub max_units: Option<i64>,
    pub funding: Funding,
    pub task: &'a str,
    pub min_quality: Option<i64>,
    pub allow_fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scored {
    pub model: String,
    /// Each 0..=10000, higher is better. An unknown value counts as 0.
    pub quality: i64,
    pub cost: i64,
    pub reliability: i64,
    pub speed: i64,
    /// Half quality, a quarter cost, 15 % reliability, 10 % speed
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeftOut {
    pub model: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub asked: String,
    pub model: String,
    /// `pinned`, `newest`, `ranked` or `fallback`
    pub how: String,
    /// Best first, if there was something to compare
    pub ranking: Vec<Scored>,
    pub left_out: Vec<LeftOut>,
    pub max_input: u64,
    pub max_output: u64,
    /// The most this can cost
    pub max_units: i64,
}

fn output(m: &Model, n: &Needs) -> u64 {
    n.output.unwrap_or(USUAL_OUTPUT.min(m.max_output))
}

/// Why this model may not answer
fn refusal(m: &Model, n: &Needs) -> Option<String> {
    let missing = n
        .capabilities
        .iter()
        .map(String::as_str)
        .chain(["chat"])
        .find(|c| !m.capabilities.iter().any(|x| x == c));
    let input = (n.input)(m);
    let out = output(m, n);
    let price = m.price(input, out);
    Some(if !m.valid() {
        "its listing is not valid".into()
    } else if m.place > n.place {
        format!("it runs at \"{}\", farther than allowed", m.place.name())
    } else if !m.licensed {
        "its licence does not allow this account".into()
    } else if !n.regions.is_empty() && !n.regions.contains(&m.region) {
        format!("it runs in the region \"{}\"", m.region)
    } else if let Some(c) = missing {
        format!("it cannot do \"{c}\"")
    } else if out > m.max_output {
        format!("it writes at most {} tokens", m.max_output)
    } else if input.saturating_add(out) > m.context {
        format!(
            "the text and the answer need more than its {} tokens",
            m.context
        )
    } else if n.funding == Funding::IncludedOnly && !m.sponsored && price > 0 {
        "included units cannot pay for it".into()
    } else if n.max_units.is_some_and(|most| price > most) {
        format!("it can cost {price} units, more than your limit")
    } else if n
        .min_quality
        .is_some_and(|q| m.quality.get(n.task).is_none_or(|x| *x < q))
    {
        format!("it has no result of that quality for \"{}\"", n.task)
    } else if !m.healthy {
        "it is not available now".into()
    } else {
        return None;
    })
}

fn rank(models: &[&Model], n: &Needs) -> Vec<Scored> {
    let price = |m: &Model| m.price((n.input)(m), output(m, n));
    let cheapest = models.iter().map(|m| price(m)).min().unwrap_or(0);
    let fastest = models
        .iter()
        .filter_map(|m| m.latency_ms)
        .min()
        .unwrap_or(0);
    // The smallest gets 10000. One is added so that nothing divides by zero.
    let share = |best: i64, x: i64| {
        let (best, x) = (best.max(0) as i128 + 1, x.max(0) as i128 + 1);
        (FULL as i128 * best / x) as i64
    };
    let mut all: Vec<_> = models
        .iter()
        .map(|m| {
            let quality = m.quality.get(n.task).copied().unwrap_or(0).clamp(0, FULL);
            let cost = share(cheapest, price(m));
            let reliability = m.reliability.unwrap_or(0).clamp(0, FULL);
            let speed = m.latency_ms.map_or(0, |l| share(fastest, l));
            Scored {
                model: m.revision(),
                quality,
                cost,
                reliability,
                speed,
                total: (50 * quality + 25 * cost + 15 * reliability + 10 * speed) / 100,
            }
        })
        .collect();
    all.sort_by(|a, b| (Reverse(a.total), &a.model).cmp(&(Reverse(b.total), &b.model)));
    all
}

/// `asked` is an exact version (`ann/rust@v3`), a name (`ann/rust`, its newest
/// version) or [`AUTO`].
pub fn choose(models: &[Model], asked: &str, n: &Needs) -> Result<Choice> {
    let mut how = "ranked";
    let mut left_out = Vec::new();
    let mut why_not = None;
    if asked != AUTO {
        let wanted = models
            .iter()
            .filter(|m| m.name == asked || m.revision() == asked)
            .max_by_key(|m| m.version);
        let error = match wanted.map(|m| (m, refusal(m, n))) {
            Some((m, None)) => {
                let how = if m.name == asked { "newest" } else { "pinned" };
                return Ok(chosen(m, asked, how, vec![], vec![], n));
            }
            Some((m, Some(reason))) => {
                let code = if m.healthy {
                    Code::NoModel
                } else {
                    Code::Unavailable
                };
                Error::new(code, format!("{} cannot be used: {reason}", m.revision()))
            }
            None => Error::new(Code::Missing, "there is no such model for this account"),
        };
        if !n.allow_fallback {
            return Err(error);
        }
        how = "fallback";
        why_not = Some(error);
    }
    let mut allowed = Vec::new();
    for m in models {
        match refusal(m, n) {
            None => allowed.push(m),
            Some(reason) => left_out.push(LeftOut {
                model: m.revision(),
                reason,
            }),
        }
    }
    left_out.sort_by(|a, b| a.model.cmp(&b.model));
    let ranking = rank(&allowed, n);
    let best = ranking
        .first()
        .and_then(|s| allowed.iter().find(|m| m.revision() == s.model));
    let Some(best) = best else {
        let mut text = match why_not {
            Some(e) => format!("{}; no other model fits", e.text),
            None => "no model fits".into(),
        };
        for l in left_out.iter().take(5) {
            text += &format!("; {}: {}", l.model, l.reason);
        }
        return Err(Error::new(Code::NoModel, text));
    };
    Ok(chosen(best, asked, how, ranking, left_out, n))
}

fn chosen(
    m: &Model,
    asked: &str,
    how: &str,
    ranking: Vec<Scored>,
    left_out: Vec<LeftOut>,
    n: &Needs,
) -> Choice {
    let (max_input, max_output) = ((n.input)(m), output(m, n));
    Choice {
        asked: asked.into(),
        model: m.revision(),
        how: how.into(),
        ranking,
        left_out,
        max_input,
        max_output,
        max_units: m.price(max_input, max_output),
    }
}

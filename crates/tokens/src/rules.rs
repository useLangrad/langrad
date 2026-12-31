//! What the user wants to be told about. The limits are a starting point and
//! no judgement: a token that breaks none can still lose all its value.

use crate::Report;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

/// Limits in percent of all tokens, unless said otherwise
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    /// The largest single holder, pool and locked tokens aside
    pub largest: f64,
    /// The ten largest together
    pub ten: f64,
    pub creator: f64,
    /// Wallets that sent the token to each other
    pub group: f64,
    /// Those who got it within the first seconds
    pub early: f64,
    /// Fewest holders
    pub holders: usize,
    /// Most other tokens of the same creator in about 13 days
    pub launches: usize,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            largest: 5.0,
            ten: 25.0,
            creator: 5.0,
            group: 10.0,
            early: 15.0,
            holders: 100,
            launches: 3,
        }
    }
}

/// The names of the limits, in the order `limit` and `found` count them
pub const NAMES: [&str; 7] = [
    "largest", "ten", "creator", "group", "early", "holders", "launches",
];
const HOLDERS: usize = 5;

/// The numbers of one token that the limits are compared with
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Measured {
    pub largest: f64,
    pub ten: f64,
    pub group: f64,
    pub early: f64,
    pub holders: usize,
    /// Only known for tokens launched directly through Pons
    pub creator: Option<f64>,
    pub launches: Option<usize>,
    /// Something no limit covers: an owner, code that can change, tokens made
    /// later, or a pool that can be emptied
    pub danger: bool,
}

impl Measured {
    pub fn of(r: &Report) -> Self {
        let free: Vec<f64> = r
            .top
            .iter()
            .filter(|h| ["wallet", "contract", "creator"].contains(&h.kind))
            .map(|h| h.share)
            .collect();
        Self {
            largest: free.first().copied().unwrap_or(0.0),
            ten: free.iter().take(10).sum(),
            group: r.groups.first().map_or(0.0, |g| g.1),
            early: r.early,
            holders: r.holders,
            creator: r.creator.as_ref().map(|c| c.holds),
            launches: r.creator.as_ref().map(|c| c.other_launches),
            danger: r.owner.is_some()
                || r.code_can_change
                || r.made_later
                || r.pool_locked == Some(false),
        }
    }

    /// What was found for the limit with this number in `NAMES`
    pub fn found(&self, rule: usize) -> Option<f64> {
        match rule {
            0 => Some(self.largest),
            1 => Some(self.ten),
            2 => self.creator,
            3 => Some(self.group),
            4 => Some(self.early),
            5 => Some(self.holders as f64),
            _ => self.launches.map(|n| n as f64),
        }
    }
}

/// Whether a limit is a whole number
pub fn counted(rule: usize) -> bool {
    rule >= HOLDERS
}

/// Holders must be at least the limit; everything else at most.
pub fn breaks(rule: usize, found: f64, limit: f64) -> bool {
    if rule == HOLDERS {
        found < limit
    } else {
        found > limit
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Check {
    pub what: &'static str,
    pub found: String,
    pub limit: String,
    pub broken: bool,
}

impl Rules {
    pub fn load(home: &Path) -> Result<Self> {
        let file = home.join("token-rules.json");
        if !file.exists() {
            return Ok(Self::default());
        }
        serde_json::from_str(&fs::read_to_string(&file)?)
            .with_context(|| format!("reading {}", file.display()))
    }

    pub fn save(&self, home: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(self)?;
        Ok(fs::write(home.join("token-rules.json"), text)?)
    }

    /// `largest=8` changes one limit.
    pub fn set(&mut self, change: &str) -> Result<()> {
        let (name, value) = change.split_once('=').context("write it as largest=8")?;
        let v: f64 = value.trim().parse().context("the limit must be a number")?;
        ensure!(v.is_finite() && v >= 0.0, "the limit must be 0 or more");
        let share = |to: &mut f64| -> Result<()> {
            ensure!(v <= 100.0, "a share is 100 percent at most");
            *to = v;
            Ok(())
        };
        match name.trim() {
            "largest" => share(&mut self.largest)?,
            "ten" => share(&mut self.ten)?,
            "creator" => share(&mut self.creator)?,
            "group" => share(&mut self.group)?,
            "early" => share(&mut self.early)?,
            "holders" => self.holders = v as usize,
            "launches" => self.launches = v as usize,
            other => anyhow::bail!(
                "there is no rule {other}; choose largest, ten, creator, group, early, holders or launches"
            ),
        }
        Ok(())
    }

    pub fn limit(&self, rule: usize) -> f64 {
        match rule {
            0 => self.largest,
            1 => self.ten,
            2 => self.creator,
            3 => self.group,
            4 => self.early,
            5 => self.holders as f64,
            _ => self.launches as f64,
        }
    }

    pub fn put(&mut self, rule: usize, limit: f64) {
        match rule {
            0 => self.largest = limit,
            1 => self.ten = limit,
            2 => self.creator = limit,
            3 => self.group = limit,
            4 => self.early = limit,
            5 => self.holders = limit as usize,
            _ => self.launches = limit as usize,
        }
    }

    /// The limits these numbers break, by name
    pub fn broken(&self, m: &Measured) -> Vec<&'static str> {
        (0..NAMES.len())
            .filter(|&i| m.found(i).is_some_and(|f| breaks(i, f, self.limit(i))))
            .map(|i| NAMES[i])
            .collect()
    }

    pub fn check(&self, r: &Report) -> Vec<Check> {
        let m = Measured::of(r);
        let most = |what, found: f64, limit: f64| Check {
            what,
            found: format!("{found:.1}%"),
            limit: format!("{limit}% at most"),
            broken: found > limit,
        };
        let is = |what, broken: bool, yes: &str, no: &str| Check {
            what,
            found: if broken { yes } else { no }.to_string(),
            limit: no.to_string(),
            broken,
        };
        let mut out = vec![
            most("largest holder", m.largest, self.largest),
            most("ten largest holders", m.ten, self.ten),
            most("largest group of linked wallets", m.group, self.group),
            most("still held by the first buyers", m.early, self.early),
            Check {
                what: "holders",
                found: r.holders.to_string(),
                limit: format!("{} at least", self.holders),
                broken: r.holders < self.holders,
            },
            is(
                "contract has an owner",
                r.owner.is_some(),
                "yes, and it may have special rights",
                "no",
            ),
            is(
                "code can be changed",
                r.code_can_change,
                "yes",
                "no known way",
            ),
            is(
                "tokens made after the start",
                r.made_later,
                "yes",
                "none so far",
            ),
        ];
        if let Some(c) = &r.creator {
            out.push(most("held by its creator", c.holds, self.creator));
            out.push(Check {
                what: "other tokens of the creator, 13 days",
                found: c.other_launches.to_string(),
                limit: format!("{} at most", self.launches),
                broken: c.other_launches > self.launches,
            });
        }
        if let Some(locked) = r.pool_locked {
            out.push(is("pool can be emptied", !locked, "yes", "no, locked"));
        }
        out
    }
}

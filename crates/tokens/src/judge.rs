//! Learning the limits from the user's own calls. A call is "keep" or "pass"
//! on a token that was looked into. Nothing hidden is trained: what comes out
//! is the same seven limits, changed where that fits the calls better, and it
//! is tried on calls it did not see before it is offered. It learns what the
//! user tends to pass on, not how a token will do.

use crate::{Measured, NAMES, Report, Rules, rules::counted};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

/// Fewer calls than this teach nothing that can be tested
pub const FEWEST: usize = 8;
/// Of each kind
pub const FEWEST_OF_A_KIND: usize = 2;
/// Older calls than the newest of these are not used
const MOST: usize = 500;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Call {
    pub token: String,
    pub symbol: String,
    pub block: u64,
    pub keep: bool,
    pub measured: Measured,
}

impl Call {
    pub fn of(r: &Report, keep: bool) -> Self {
        Self {
            token: r.token.to_lowercase(),
            symbol: r.symbol.clone(),
            block: r.block,
            keep,
            measured: Measured::of(r),
        }
    }
}

fn file(home: &Path) -> PathBuf {
    home.join("token-calls.jsonl")
}

fn before(home: &Path) -> PathBuf {
    home.join("token-rules.before.json")
}

fn seen(home: &Path) -> PathBuf {
    home.join("token-seen.json")
}

/// Remember the token that was looked into last, so that a call needs no
/// second reading of the chain.
pub fn saw(home: &Path, r: &Report) -> Result<()> {
    Ok(fs::write(
        seen(home),
        serde_json::to_string(&Call::of(r, false))?,
    )?)
}

/// The token looked into last, or the one with this address if it was that
pub fn last_seen(home: &Path, token: Option<&str>) -> Option<Call> {
    let call: Call = serde_json::from_str(&fs::read_to_string(seen(home)).ok()?).ok()?;
    token
        .is_none_or(|t| t.eq_ignore_ascii_case(&call.token))
        .then_some(call)
}

pub fn record(home: &Path, call: &Call) -> Result<()> {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file(home))?;
    Ok(writeln!(f, "{}", serde_json::to_string(call)?)?)
}

/// All calls, oldest first. A later call on a token replaces the earlier one.
pub fn calls(home: &Path) -> Result<Vec<Call>> {
    let Ok(text) = fs::read_to_string(file(home)) else {
        return Ok(vec![]);
    };
    let mut all: Vec<Call> = vec![];
    for (n, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let call: Call = serde_json::from_str(line)
            .with_context(|| format!("line {} of {}", n + 1, file(home).display()))?;
        all.retain(|c| c.token != call.token);
        all.push(call);
    }
    Ok(all)
}

/// Take back the call on a token. Says whether there was one.
pub fn forget(home: &Path, token: &str) -> Result<bool> {
    let all = calls(home)?;
    let rest: Vec<String> = all
        .iter()
        .filter(|c| !c.token.eq_ignore_ascii_case(token))
        .map(|c| serde_json::to_string(c).map(|l| l + "\n"))
        .collect::<Result<_, _>>()?;
    fs::write(file(home), rest.concat())?;
    Ok(rest.len() < all.len())
}

/// Whether these limits would have said "pass"
pub fn says_pass(rules: &Rules, m: &Measured) -> bool {
    !rules.broken(m).is_empty()
}

fn right(rules: &Rules, calls: &[&Call]) -> usize {
    calls
        .iter()
        .filter(|c| says_pass(rules, &c.measured) != c.keep)
        .count()
}

/// How many calls the limits agree with, and how few limits kept tokens
/// break. The second number lets a kept token that breaks two limits be
/// reached one limit at a time.
fn score(rules: &Rules, calls: &[&Call]) -> (usize, usize) {
    let breaks: usize = calls
        .iter()
        .filter(|c| c.keep)
        .map(|c| rules.broken(&c.measured).len())
        .sum();
    (right(rules, calls), usize::MAX - breaks)
}

/// The limits worth trying for one rule: one between each two values that
/// were seen, and one that nothing seen breaks.
fn candidates(rule: usize, calls: &[&Call]) -> Vec<f64> {
    let mut seen: Vec<f64> = calls
        .iter()
        .filter_map(|c| c.measured.found(rule))
        .collect();
    seen.sort_by(f64::total_cmp);
    seen.dedup();
    let holders = NAMES[rule] == "holders";
    let mut out: Vec<f64> = seen
        .windows(2)
        .map(|w| {
            let middle = (w[0] + w[1]) / 2.0;
            if holders {
                middle.ceil()
            } else if counted(rule) {
                middle.floor()
            } else {
                // A round number if one lies between, as a person would set it
                let round = (middle * 10.0).round() / 10.0;
                if w[0] <= round && round < w[1] {
                    round
                } else {
                    middle
                }
            }
        })
        .collect();
    out.extend(if holders { seen.first() } else { seen.last() });
    out
}

/// The limits that agree with most of these calls, starting from the user's
/// own and leaving every limit alone that need not change.
fn fit(start: &Rules, calls: &[&Call]) -> Rules {
    let mut best = start.clone();
    let mut reached = score(&best, calls);
    let tries: Vec<Vec<f64>> = (0..NAMES.len()).map(|r| candidates(r, calls)).collect();
    loop {
        let mut moved = false;
        for (rule, tries) in tries.iter().enumerate() {
            for &limit in tries {
                let mut tried = best.clone();
                tried.put(rule, limit);
                let s = score(&tried, calls);
                if s > reached {
                    (best, reached, moved) = (tried, s, true);
                }
            }
        }
        if !moved {
            break;
        }
    }
    for rule in 0..NAMES.len() {
        let mut back = best.clone();
        back.put(rule, start.limit(rule));
        if back != best && right(&back, calls) >= right(&best, calls) {
            best = back;
        }
    }
    best
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Change {
    pub rule: &'static str,
    pub from: f64,
    pub to: f64,
}

/// What the calls taught, and how it did on calls it had not seen
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Lesson {
    /// Calls that were used
    pub calls: usize,
    pub kept: usize,
    pub passed: usize,
    /// Passed tokens with a danger no limit covers: the danger explains them
    pub set_aside: usize,
    pub before: Rules,
    pub after: Rules,
    pub changes: Vec<Change>,
    /// Calls the user's limits agree with. They were not made from these
    /// calls, so this is a fair number.
    pub old_right: usize,
    /// Each call judged by limits learned from all the others
    pub new_right: usize,
    /// Calls the offered limits agree with, the ones they were made from
    pub fits: usize,
    /// Only then are the new limits offered
    pub better: bool,
    /// Tokens the offered limits still judge differently from the user
    pub differs: Vec<String>,
}

fn of_a_kind(calls: &[&Call]) -> (usize, usize) {
    let kept = calls.iter().filter(|c| c.keep).count();
    (kept, calls.len() - kept)
}

pub fn learn(rules: &Rules, all: &[Call]) -> Result<Lesson> {
    let newest = &all[all.len().saturating_sub(MOST)..];
    let used: Vec<&Call> = newest
        .iter()
        .filter(|c| c.keep || !c.measured.danger)
        .collect();
    let (kept, passed) = of_a_kind(&used);
    ensure!(
        used.len() >= FEWEST && kept.min(passed) >= FEWEST_OF_A_KIND,
        "{kept} kept and {passed} passed tokens can be learned from so far. It takes {FEWEST} calls, \
         and {FEWEST_OF_A_KIND} of each kind. A passed token with an owner, changeable code, tokens \
         made later or a pool that can be emptied does not count: that already explains the pass."
    );
    let new_right = (0..used.len())
        .filter(|&i| {
            let mut rest = used.clone();
            let held = rest.remove(i);
            says_pass(&fit(rules, &rest), &held.measured) != held.keep
        })
        .count();
    let after = fit(rules, &used);
    let old_right = right(rules, &used);
    let changes: Vec<Change> = (0..NAMES.len())
        .filter(|&r| rules.limit(r) != after.limit(r))
        .map(|r| Change {
            rule: NAMES[r],
            from: rules.limit(r),
            to: after.limit(r),
        })
        .collect();
    Ok(Lesson {
        calls: used.len(),
        kept,
        passed,
        set_aside: newest.len() - used.len(),
        before: rules.clone(),
        fits: right(&after, &used),
        differs: used
            .iter()
            .filter(|c| says_pass(&after, &c.measured) == c.keep)
            .map(|c| c.token.clone())
            .collect(),
        better: new_right > old_right && !changes.is_empty(),
        after,
        changes,
        old_right,
        new_right,
    })
}

/// Use the offered limits. The limits of before stay beside them for `undo`.
pub fn keep(home: &Path, lesson: &Lesson) -> Result<()> {
    ensure!(
        lesson.better,
        "the new limits did no better on calls they had not seen, so yours stay"
    );
    fs::write(before(home), serde_json::to_string_pretty(&lesson.before)?)?;
    lesson.after.save(home)
}

/// Whether a lesson was kept that `undo` can take back
pub fn can_undo(home: &Path) -> bool {
    before(home).exists()
}

/// Go back to the limits of before the last lesson that was kept.
pub fn undo(home: &Path) -> Result<Rules> {
    let text = fs::read_to_string(before(home))
        .ok()
        .context("no lesson was kept, so there is nothing to go back to")?;
    let rules: Rules = serde_json::from_str(&text)?;
    rules.save(home)?;
    fs::remove_file(before(home))?;
    Ok(rules)
}

//! What a set of positions is worth, calculated exactly from tables that the
//! person supplies. It fetches nothing and buys nothing.

use crate::{
    date,
    decimal::Decimal,
    money,
    sheet::{self, Cell, MOST_DIGITS, Sheet},
    text,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{cmp::Reverse, collections::HashSet};

pub const NOTICE: &str = "This is a calculation from your own files, not financial advice. Nothing was bought, sold or sent.";

const LONGEST: usize = 5_000_000;
const MOST_ROWS: usize = 20_000;

/// One thing that is owned. What the file does not say, or says unclearly,
/// is None.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Position {
    /// Line in the file
    pub line: u64,
    pub name: String,
    pub quantity: Option<Decimal>,
    /// For one piece. Money itself has the price 1.
    pub price: Option<Decimal>,
    pub currency: Option<String>,
    pub time: Option<i64>,
    pub source: Option<String>,
}

/// One `from` costs `rate` of `to`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rate {
    pub line: u64,
    pub from: String,
    pub to: String,
    pub rate: Decimal,
    pub time: i64,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Import<T> {
    pub rows: Vec<T>,
    /// What was not read, and why
    pub problems: Vec<String>,
}

struct Table {
    rows: Vec<(u64, Vec<String>)>,
    columns: Vec<Option<usize>>,
}

/// `wanted` are the columns with their other names; the ones before `needed`
/// must be there.
fn table(all: &str, wanted: &[&[&str]], needed: usize) -> Result<Table> {
    ensure!(
        all.len() <= LONGEST,
        "this file is too large, at most 5 MB are read"
    );
    let all = text::clean(all);
    let first = all.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let mark = [';', '\t']
        .into_iter()
        .find(|m| first.contains(*m))
        .unwrap_or(',');
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(mark as u8)
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(all.as_bytes());
    let heads: Vec<String> = reader.headers()?.iter().map(text::same).collect();
    let mut columns = Vec::new();
    for (i, names) in wanted.iter().enumerate() {
        let mut places = (0..heads.len()).filter(|c| names.contains(&heads[*c].as_str()));
        let place = places.next();
        ensure!(
            places.next().is_none(),
            "the file has two columns for {}",
            names[0]
        );
        ensure!(
            place.is_some() || i >= needed,
            "the file needs a column named {}",
            names[0]
        );
        columns.push(place);
    }
    let mut rows = Vec::new();
    for r in reader.records() {
        let r = r?;
        if r.iter().all(str::is_empty) {
            continue;
        }
        ensure!(
            rows.len() < MOST_ROWS,
            "this file has too many rows, at most {MOST_ROWS} are read"
        );
        let line = r.position().map_or(0, csv::Position::line);
        rows.push((line, r.iter().map(String::from).collect()));
    }
    Ok(Table { rows, columns })
}

impl Table {
    fn get<'a>(&self, row: &'a [String], column: usize) -> &'a str {
        self.columns[column]
            .and_then(|c| row.get(c))
            .map_or("", String::as_str)
    }
}

fn code(s: &str) -> Option<String> {
    let s = s.to_uppercase();
    money::places(&s).map(|_| s)
}

/// Columns: name, quantity, price, currency, and if known time and source
pub fn positions(csv: &str) -> Result<Import<Position>> {
    let t = table(
        csv,
        &[
            &["name", "asset", "symbol", "position"],
            &["quantity", "qty", "amount", "units"],
            &["price", "unit price"],
            &["currency"],
            &["time", "price time", "date", "as of"],
            &["source", "price source"],
        ],
        4,
    )?;
    let mut rows = Vec::new();
    let mut problems = Vec::new();
    for (line, r) in &t.rows {
        let mut say = |s: String| problems.push(format!("line {line}: {s}"));
        let mut number = |what: &str, s: &str| {
            if s.is_empty() {
                return None;
            }
            match money::read(s, None, false) {
                Ok(a) if a.currency.is_none() => Some(a.value),
                Ok(_) => {
                    say(format!("the {what} must be a plain number"));
                    None
                }
                Err(e) => {
                    say(format!("the {what} is unclear, {e}"));
                    None
                }
            }
        };
        let quantity = number("quantity", t.get(r, 1));
        let price = number("price", t.get(r, 2)).filter(|p| {
            let good = p.sign() >= 0;
            if !good {
                say("the price is below zero".into());
            }
            good
        });
        let name = text::clip(t.get(r, 0), 200);
        let written = t.get(r, 3);
        let currency = code(written);
        if currency.is_none() && !written.is_empty() {
            say(format!(
                "the currency \"{}\" is not known here",
                text::clip(written, 20)
            ));
        }
        let when = t.get(r, 4);
        let time = date::time(when);
        if time.is_none() && !when.is_empty() {
            say("the time must look like 2026-03-12T09:30:00Z".into());
        }
        let source = t.get(r, 5);
        rows.push(Position {
            line: *line,
            name,
            quantity,
            price,
            currency,
            time,
            source: (!source.is_empty()).then(|| text::clip(source, 200)),
        });
    }
    Ok(Import { rows, problems })
}

/// Columns: from, to, rate, time, source. A row without all of them is not
/// used, only reported.
pub fn rates(csv: &str) -> Result<Import<Rate>> {
    let t = table(
        csv,
        &[
            &["from", "base"],
            &["to", "quote"],
            &["rate"],
            &["time", "date", "as of"],
            &["source"],
        ],
        5,
    )?;
    let mut rows = Vec::new();
    let mut problems = Vec::new();
    for (line, r) in &t.rows {
        let one = || -> Result<Rate, String> {
            let currency = |s: &str| {
                code(s).ok_or(format!(
                    "the currency \"{}\" is not known here",
                    text::clip(s, 20)
                ))
            };
            let (from, to) = (currency(t.get(r, 0))?, currency(t.get(r, 1))?);
            if from == to {
                return Err("both currencies are the same".into());
            }
            let rate = money::read(t.get(r, 2), None, false)?;
            if rate.value.sign() <= 0 || rate.currency.is_some() {
                return Err("the rate must be a plain number above zero".into());
            }
            let time = date::time(t.get(r, 3))
                .ok_or("a rate needs a time such as 2026-03-12T09:30:00Z")?;
            let source = text::clip(t.get(r, 4), 200);
            if source.is_empty() {
                return Err("a rate needs a source".into());
            }
            Ok(Rate {
                line: *line,
                from,
                to,
                rate: rate.value,
                time,
                source,
            })
        };
        match one() {
            Ok(r) => rows.push(r),
            Err(e) => problems.push(format!("line {line}: not used, {e}")),
        }
    }
    Ok(Import { rows, problems })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "of", content = "name", rename_all = "snake_case")]
pub enum Target {
    EveryPrice,
    /// The price of the positions with this name
    Price(String),
    /// What one unit of this currency is worth
    Currency(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    #[serde(flatten)]
    pub target: Target,
    /// `-10` makes it ten percent smaller
    pub percent: Decimal,
}

/// "What if". Several changes to the same price are multiplied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
    pub name: String,
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// The currency of the result
    pub currency: String,
    /// Seconds after which a price or a rate is too old
    pub fresh: i64,
    pub scenario: Option<Scenario>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// In the total
    Counted,
    /// Calculated, but not in the total
    Stale,
    /// Could not be calculated
    Missing,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Used {
    pub from: String,
    pub to: String,
    /// After the changes of the scenario
    pub rate: Decimal,
    /// The rate was given the other way round, so the value is divided by it.
    pub divided: bool,
    pub time: i64,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    pub position: Position,
    /// After the changes of the scenario
    pub price: Option<Decimal>,
    pub rate: Option<Used>,
    /// In the currency of the result
    pub value: Option<Decimal>,
    pub state: State,
    pub why: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub notice: &'static str,
    /// The same input always has the same number.
    pub id: String,
    pub calculated: i64,
    pub settings: Settings,
    pub lines: Vec<Line>,
    /// Only the lines that are counted
    pub total: Decimal,
    /// With the lines whose prices or rates are too old
    pub with_stale: Decimal,
    /// Nothing is stale or missing
    pub complete: bool,
    pub assumptions: Vec<String>,
    /// Problems of the files and of the lines
    pub problems: Vec<String>,
}

fn factor(scenario: Option<&Scenario>, hits: impl Fn(&Target) -> bool) -> Result<Decimal> {
    let mut f = Decimal::whole(1);
    for c in scenario.iter().flat_map(|s| &s.changes) {
        if hits(&c.target) {
            let part = c.percent.times(Decimal::new(1, 2)?)?;
            f = f.times(Decimal::whole(1).plus(part)?)?;
        }
    }
    Ok(f)
}

/// The newest rate that is not from the future. None if there are two
/// different ones for the same moment.
fn newest<'a>(rates: &'a [Rate], from: &str, to: &str, now: i64) -> Result<&'a Rate, String> {
    let either = |r: &&Rate| (r.from == from && r.to == to) || (r.from == to && r.to == from);
    let all: Vec<&Rate> = rates.iter().filter(either).collect();
    let mut past: Vec<&Rate> = all.iter().copied().filter(|r| r.time <= now).collect();
    past.sort_by_key(|r| (Reverse(r.time), r.from != from, r.line));
    let Some(best) = past.first() else {
        return Err(if all.is_empty() {
            format!("there is no rate between {from} and {to}")
        } else {
            format!("the rate between {from} and {to} is from the future")
        });
    };
    if past
        .iter()
        .any(|r| r.time == best.time && r.from == best.from && r.rate != best.rate)
    {
        return Err(format!(
            "there are two different rates between {from} and {to} for the same time"
        ));
    }
    Ok(best)
}

fn check_settings(positions: &[Position], s: &Settings) -> Result<()> {
    ensure!(
        money::places(&s.currency).is_some(),
        "choose a currency for the result, such as USD"
    );
    ensure!(s.fresh > 0, "say after how many seconds a rate is too old");
    let Some(scenario) = &s.scenario else {
        return Ok(());
    };
    ensure!(
        (1..=100).contains(&scenario.changes.len()),
        "a scenario needs 1 to 100 changes"
    );
    let mut seen = HashSet::new();
    for c in &scenario.changes {
        ensure!(
            c.percent >= Decimal::whole(-100) && c.percent <= Decimal::whole(100_000),
            "a change must be between -100 and 100000 percent"
        );
        let (word, found) = match &c.target {
            Target::EveryPrice => ("every price", true),
            Target::Price(n) => (n.as_str(), positions.iter().any(|p| p.name == *n)),
            Target::Currency(n) => (
                n.as_str(),
                *n != s.currency
                    && positions
                        .iter()
                        .any(|p| p.currency.as_deref() == Some(n.as_str())),
            ),
        };
        ensure!(
            found,
            "the scenario changes \"{word}\", but that changes nothing here"
        );
        ensure!(
            seen.insert(serde_json::to_string(&c.target)?),
            "the scenario changes \"{word}\" twice"
        );
    }
    Ok(())
}

/// The value of all positions in one currency
pub fn calculate(
    positions: &Import<Position>,
    rates: &Import<Rate>,
    settings: &Settings,
    now: i64,
) -> Result<Report> {
    check_settings(&positions.rows, settings)?;
    let to = &settings.currency;
    let places = money::places(to).context("this currency is not known")?;
    let scenario = settings.scenario.as_ref();
    let mut lines = Vec::new();
    let (mut total, mut stale_total) = (Decimal::ZERO, Decimal::ZERO);
    for p in &positions.rows {
        let mut why = Vec::new();
        let mut stale = false;
        let mut age = |what: &str, time: Option<i64>, why: &mut Vec<String>| match time {
            None => {
                stale = true;
                why.push(format!("nobody knows how old the {what} is"));
                true
            }
            Some(t) if t > now => {
                why.push(format!("the {what} is from the future"));
                false
            }
            Some(t) => {
                if now - t > settings.fresh {
                    stale = true;
                    why.push(format!("the {what} is too old, from {}", date::shown(t)));
                }
                true
            }
        };
        // Money itself: ten euros are worth ten euros at any time.
        let cash = p.currency.is_some() && code(&p.name) == p.currency;
        let mut price = None;
        if cash && p.price.is_none_or(|x| x == Decimal::whole(1)) {
            price = Some(Decimal::whole(1));
        } else if let Some(x) = p.price {
            if age("price", p.time, &mut why) {
                let f = factor(scenario, |t| match t {
                    Target::EveryPrice => true,
                    Target::Price(n) => *n == p.name,
                    Target::Currency(_) => false,
                })?;
                price = Some(x.times(f)?);
            }
            if p.source.is_none() {
                why.push("the price has no source".into());
            }
        } else {
            why.push("the price is missing".into());
        }
        if p.quantity.is_none() {
            why.push("the quantity is missing".into());
        }
        let mut rate = None;
        let mut value = None;
        if let Some(from) = &p.currency {
            if from != to {
                match newest(&rates.rows, from, to, now) {
                    Err(e) => why.push(e),
                    Ok(r) => {
                        age("rate", Some(r.time), &mut why);
                        let divided = r.from != *from;
                        let f =
                            factor(scenario, |t| matches!(t, Target::Currency(n) if n == from))?;
                        // A currency that gains is divided by a smaller rate.
                        // That is not always exact, so it is turned around.
                        let (rate_now, divided) = if divided && f != Decimal::whole(1) {
                            (f.over(r.rate, 15)?, false)
                        } else {
                            (r.rate.times(f)?, divided)
                        };
                        rate = Some(Used {
                            from: from.clone(),
                            to: to.clone(),
                            rate: rate_now,
                            divided,
                            time: r.time,
                            source: r.source.clone(),
                        });
                    }
                }
            }
            if let (Some(q), Some(x)) = (p.quantity, price) {
                let own = q.times(x)?;
                value = match &rate {
                    Some(u) if u.divided => Some(own.over(u.rate, places)?),
                    Some(u) => Some(own.times(u.rate)?.round(places)?),
                    None if from == to => Some(own.round(places)?),
                    None => None,
                };
            }
        } else {
            why.push("the currency is missing".into());
        }
        let state = match value {
            None => State::Missing,
            Some(v) if stale => {
                stale_total = stale_total.plus(v)?;
                State::Stale
            }
            Some(v) => {
                total = total.plus(v)?;
                State::Counted
            }
        };
        lines.push(Line {
            position: p.clone(),
            price,
            rate,
            value,
            state,
            why,
        });
    }
    let mut assumptions = vec![
        format!("The time of the calculation is {}.", date::shown(now)),
        format!(
            "Prices and rates older than {} seconds are not in the total.",
            settings.fresh
        ),
        format!(
            "Each line is rounded once to {places} decimals, halves away from zero. The total is the sum of the rounded lines."
        ),
        "The newest rate between two currencies is used. If it is given the other way round, the value is divided by it. No rate is built from two others.".into(),
        "Fees and taxes are not included.".into(),
    ];
    if let Some(s) = scenario {
        for c in &s.changes {
            let what = match &c.target {
                Target::EveryPrice => "every price".to_string(),
                Target::Price(n) => format!("the price of {n}"),
                Target::Currency(n) => format!("the value of {n}"),
            };
            assumptions.push(format!(
                "Scenario \"{}\": {what} changes by {} percent. This is an assumption, not a forecast.",
                text::clip(&s.name, 100),
                c.percent
            ));
        }
    }
    let mut problems: Vec<String> = Vec::new();
    problems.extend(positions.problems.iter().map(|p| format!("positions, {p}")));
    problems.extend(rates.problems.iter().map(|p| format!("rates, {p}")));
    for l in &lines {
        for w in &l.why {
            problems.push(format!(
                "{} (line {}): {w}",
                l.position.name, l.position.line
            ));
        }
    }
    let input = serde_json::to_vec(&(&positions.rows, &rates.rows, settings, now))?;
    let id = Sha256::digest(&input)[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(Report {
        notice: NOTICE,
        id,
        calculated: now,
        settings: settings.clone(),
        complete: !lines.is_empty() && lines.iter().all(|l| l.state == State::Counted),
        lines,
        total,
        with_stale: total.plus(stale_total)?,
        assumptions,
        problems,
    })
}

impl Report {
    /// The whole calculation with formulas, times and sources
    pub fn sheets(&self) -> Result<Vec<Sheet>> {
        let to = &self.settings.currency;
        let places = money::places(to).unwrap_or(2);
        let fits = |d: Decimal| d.digits() <= MOST_DIGITS;
        let number = |d: Option<Decimal>| match d {
            None => Cell::text("missing"),
            Some(d) if fits(d) => Cell::Number(d),
            Some(d) => Cell::text(d.to_string()),
        };
        let heads = [
            "Position",
            "Quantity",
            "Price",
            "Currency",
            "Price time",
            "Price source",
            "Rate",
            "Rate use",
            "Rate time",
            "Rate source",
            "Value",
            "State",
            "In total",
            "Remarks",
        ];
        let mut rows = vec![
            vec![Cell::text(self.notice)],
            vec![
                Cell::text(format!("Calculation {}", self.id)),
                Cell::text(date::shown(self.calculated)),
                Cell::text(format!("in {to}")),
            ],
            vec![],
            heads.iter().map(|h| Cell::Heading(h.to_string())).collect(),
        ];
        let first = rows.len() + 1;
        for l in &self.lines {
            let r = rows.len() + 1;
            let p = &l.position;
            let time = |t: Option<i64>| Cell::text(t.map_or("unknown".into(), date::shown));
            let known = [
                p.quantity,
                l.price,
                l.value,
                l.rate.as_ref().map(|r| r.rate),
            ];
            let exact = known.iter().flatten().all(|d| fits(*d));
            let value = match (l.value, &l.rate) {
                (Some(v), u) if exact => {
                    let sign = match u {
                        Some(u) if u.divided => format!("/G{r}"),
                        Some(_) => format!("*G{r}"),
                        None => String::new(),
                    };
                    Cell::formula(&format!("ROUND(B{r}*C{r}{sign},{places})"), v)?
                }
                (v, _) => number(v),
            };
            let counted = l.state == State::Counted;
            let state = match l.state {
                State::Counted => "counted",
                State::Stale => "stale, not in the total",
                State::Missing => "missing, not in the total",
            };
            let mut row = vec![
                Cell::text(&p.name),
                number(p.quantity),
                number(l.price),
                Cell::text(p.currency.as_deref().unwrap_or("missing")),
                time(p.time),
                Cell::text(p.source.as_deref().unwrap_or("unknown")),
            ];
            match &l.rate {
                Some(u) => row.extend([
                    number(Some(u.rate)),
                    Cell::text(if u.divided { "divided" } else { "multiplied" }),
                    Cell::text(date::shown(u.time)),
                    Cell::text(&u.source),
                ]),
                None => row.extend([Cell::Empty, Cell::Empty, Cell::Empty, Cell::Empty]),
            }
            let part = match (l.value, counted) {
                (Some(v), true) if fits(v) => Cell::formula(&format!("K{r}"), v)?,
                (Some(v), true) => number(Some(v)),
                _ => Cell::Empty,
            };
            row.extend([value, Cell::text(state), part, Cell::text(l.why.join("; "))]);
            rows.push(row);
        }
        let last = rows.len();
        let summable = self
            .lines
            .iter()
            .filter(|l| l.state == State::Counted)
            .all(|l| l.value.is_some_and(fits));
        let total = if last >= first && summable && fits(self.total) {
            Cell::formula(&format!("SUM(M{first}:M{last})"), self.total)?
        } else {
            number(Some(self.total))
        };
        let mut line = vec![Cell::Heading("Total".into())];
        line.resize(12, Cell::Empty);
        line.push(total);
        if !self.complete {
            line.push(Cell::text(
                "incomplete: stale or missing values are left out",
            ));
        }
        rows.push(line);
        rows.push(vec![]);
        rows.extend(self.assumptions.iter().map(|a| vec![Cell::text(a)]));
        rows.extend(self.problems.iter().map(|a| vec![Cell::text(a)]));
        Ok(vec![Sheet {
            name: "Calculation".into(),
            rows,
        }])
    }

    pub fn csv(&self) -> Result<String> {
        sheet::csv(&self.sheets()?[0])
    }
}

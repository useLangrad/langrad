//! Reads invoices with code only, no model. What cannot be read, or can be
//! read in two ways, is marked and never filled in.

use crate::{
    date,
    decimal::Decimal,
    money::{self, Marks},
    sheet::{Cell, Sheet},
    text,
};
use anyhow::{Result, ensure};
use regex::Regex;
use serde::Serialize;
use std::{collections::BTreeSet, sync::LazyLock};

const LONGEST: usize = 1_000_000;
const MOST_LINES: usize = 5_000;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Field<T> {
    Read(T),
    Missing,
    /// There is something, but it is not certain what. Says why.
    Unclear(String),
}

impl<T: Copy> Field<T> {
    pub fn get(&self) -> Option<T> {
        match self {
            Self::Read(x) => Some(*x),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    /// Row in the document, from 1
    pub row: usize,
    pub description: String,
    pub quantity: Field<Decimal>,
    pub price: Field<Decimal>,
    pub amount: Field<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Check {
    pub what: String,
    pub calculated: Option<Decimal>,
    pub written: Option<Decimal>,
    /// None if a value is missing, so that nobody can tell
    pub right: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Invoice {
    pub number: Field<String>,
    /// As year-month-day
    pub date: Field<String>,
    pub currency: Field<String>,
    pub lines: Vec<Line>,
    pub subtotal: Field<Decimal>,
    pub discount: Field<Decimal>,
    pub shipping: Field<Decimal>,
    /// All taxes together
    pub tax: Field<Decimal>,
    /// In percent, if there is exactly one
    pub tax_rate: Field<Decimal>,
    pub total: Field<Decimal>,
    pub checks: Vec<Check>,
    /// What a person must look at
    pub issues: Vec<String>,
    /// Everything was read, and every check is right
    pub adds_up: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Column {
    Description,
    Quantity,
    Price,
    Amount,
    Other,
}

struct Row {
    number: usize,
    cells: Vec<String>,
}

impl Row {
    fn joined(&self) -> String {
        let full: Vec<&str> = self
            .cells
            .iter()
            .map(String::as_str)
            .filter(|c| !c.is_empty())
            .collect();
        full.join(" ")
    }
}

fn column(heading: &str) -> Column {
    let words = text::words(heading);
    let has = |list: &[&str]| {
        list.iter()
            .any(|w| words.contains(&text::words(w).concat()))
    };
    if has(&[
        "code",
        "no",
        "number",
        "sku",
        "tax",
        "vat",
        "gst",
        "discount",
        "কর",
        "ভ্যাট",
    ]) || heading.contains('#')
    {
        Column::Other
    } else if has(&[
        "description",
        "item",
        "items",
        "service",
        "services",
        "product",
        "details",
        "particulars",
        "বিবরণ",
        "পণ্য",
    ]) {
        Column::Description
    } else if has(&["qty", "quantity", "hours", "hrs", "units", "পরিমাণ"]) {
        Column::Quantity
    } else if has(&["price", "rate", "cost", "দর", "মূল্য"]) {
        Column::Price
    } else if has(&["amount", "total", "মোট"]) {
        Column::Amount
    } else {
        Column::Other
    }
}

/// The columns of a table heading, if the row is one
fn heading(row: &Row) -> Option<Vec<Column>> {
    let full = row.cells.iter().filter(|c| !c.is_empty()).count();
    let columns: Vec<Column> = if full >= 2 {
        row.cells.iter().map(|c| column(c)).collect()
    } else {
        let line = row.joined();
        let words = line
            .split_whitespace()
            .filter(|w| !matches!(text::same(w).as_str(), "unit" | "line") && !w.starts_with('('));
        let columns: Vec<Column> = words.map(column).collect();
        if columns.contains(&Column::Other) {
            return None;
        }
        columns
    };
    (columns.contains(&Column::Description) && columns.contains(&Column::Amount)).then_some(columns)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Sum {
    Subtotal,
    Discount,
    Shipping,
    Tax,
    Total,
    Due,
    Paid,
}

/// Longer ones first, where one starts with another
const LABELS: [(&str, Sum); 32] = [
    ("total excluding tax", Sum::Subtotal),
    ("total excl tax", Sum::Subtotal),
    ("subtotal", Sum::Subtotal),
    ("sub total", Sum::Subtotal),
    ("net total", Sum::Subtotal),
    ("net amount", Sum::Subtotal),
    ("উপমোট", Sum::Subtotal),
    ("discount", Sum::Discount),
    ("ছাড়", Sum::Discount),
    ("shipping", Sum::Shipping),
    ("delivery", Sum::Shipping),
    ("freight", Sum::Shipping),
    ("sales tax", Sum::Tax),
    ("total tax", Sum::Tax),
    ("total vat", Sum::Tax),
    ("tax", Sum::Tax),
    ("vat", Sum::Tax),
    ("gst", Sum::Tax),
    ("ভ্যাট", Sum::Tax),
    ("কর", Sum::Tax),
    ("grand total", Sum::Total),
    ("invoice total", Sum::Total),
    ("total including tax", Sum::Total),
    ("total incl tax", Sum::Total),
    ("total amount", Sum::Total),
    ("total due", Sum::Due),
    ("amount due", Sum::Due),
    ("balance due", Sum::Due),
    ("amount paid", Sum::Paid),
    ("total", Sum::Total),
    ("সর্বমোট", Sum::Total),
    ("মোট", Sum::Total),
];

/// What a line such as `VAT (20%): 20.00` says: kind, rate and sum as written
fn summary(line: &str) -> Option<(Sum, Option<String>, Option<String>)> {
    static RATE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[(@]?\s*(\d+(?:[.,]\d+)?)\s*%\s*\)?").unwrap());
    let all = text::same(line).replace("sub-total", "subtotal");
    let (kind, rest) = LABELS.iter().find_map(|(label, kind)| {
        let rest = all.strip_prefix(&text::same(label))?;
        (!rest.starts_with(text::is_word)).then_some((*kind, rest))
    })?;
    let rate = RATE.captures(rest).map(|c| c[1].to_string());
    let rest = RATE.replace(rest, " ").to_uppercase();
    let value = rest.trim_matches(|c: char| c.is_whitespace() || ":.=".contains(c));
    let mut bare = value.to_string();
    if let Some((code, more)) = value
        .strip_prefix('(')
        .and_then(|v| v.split_once(')'))
        .filter(|(code, _)| money::is_currency(code))
    {
        bare = format!("{code} {}", more.trim_matches([':', ' ']));
    }
    let other_word = bare.split_whitespace().any(|w| {
        !money::is_currency(w)
            && w.chars().filter(|c| text::is_word(*c)).count() > 1
            && !w.contains(|c: char| c.is_ascii_digit())
    });
    if other_word {
        return None;
    }
    let value = (!bare.is_empty()).then_some(bare);
    (rate.is_some() || value.is_some()).then_some((kind, rate, value))
}

/// Combine what several rows say about the same sum
fn one(name: &str, all: &[Field<Decimal>], issues: &mut Vec<String>) -> Field<Decimal> {
    let Some(first) = all.first() else {
        return Field::Missing;
    };
    if let Some(bad) = all.iter().find(|f| matches!(f, Field::Unclear(_))) {
        return bad.clone();
    }
    if all.iter().any(|f| f != first) {
        let values: Vec<String> = all
            .iter()
            .filter_map(Field::get)
            .map(|d| d.to_string())
            .collect();
        let why = format!("the {name} is given as {}", values.join(" and as "));
        issues.push(why.clone());
        return Field::Unclear(why);
    }
    first.clone()
}

fn find(all: &str, pattern: &Regex) -> Option<String> {
    pattern.captures(all).map(|c| c[1].to_string())
}

fn invoice_date(all: &str) -> Field<String> {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?im)^.*?\b(?:invoice date|date of issue|issue date|issued|date|তারিখ)\s*[:.]?\s*(.+)$")
            .unwrap()
    });
    let labels: Vec<String> = LABEL
        .captures_iter(all)
        .filter(|c| !text::same(&c[0]).contains("due date"))
        .map(|c| c[1].to_string())
        .collect();
    for label in labels {
        let found = crate::write::extract(&label, &[]);
        let Some(day) = found
            .iter()
            .find(|f| f.kind == crate::write::Kind::Date && !f.key.contains(':'))
        else {
            continue;
        };
        let parts: Vec<i64> = day.key.split('-').filter_map(|p| p.parse().ok()).collect();
        return match parts[..] {
            [y, m, d] if date::days(y, m, d).is_some() => Field::Read(day.key.clone()),
            _ => Field::Unclear(format!("\"{}\" can be read in two ways", day.text)),
        };
    }
    Field::Missing
}

fn currency(all: &str, issues: &mut Vec<String>) -> Field<String> {
    static CODE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:\b(?i:currency)\s*:?\s*|\()([A-Z]{3})\b|\b([A-Z]{3})[ \t]*-?\d|\d[ \t]*([A-Z]{3})\b|(US\$|[$€£৳₹¥])",
        )
        .unwrap()
    });
    let all = text::ascii_digits(all);
    let mut found = BTreeSet::new();
    for c in CODE.captures_iter(&all) {
        let word = c.iter().skip(1).flatten().next().map_or("", |m| m.as_str());
        if let Ok(a) = money::read(&format!("{word}1"), None, false) {
            found.extend(a.currency);
        }
    }
    let exact: Vec<&String> = found
        .iter()
        .filter(|c| money::places(c).is_some())
        .collect();
    let why = match (exact[..].len(), found.len()) {
        (1, _) => return Field::Read(exact[0].clone()),
        (0, 0) => {
            issues.push("no currency was found".into());
            return Field::Missing;
        }
        (0, _) => "the currency sign does not say which country's currency it is".to_string(),
        _ => {
            let all: Vec<&str> = exact.iter().map(|s| s.as_str()).collect();
            format!("several currencies were found: {}", all.join(", "))
        }
    };
    issues.push(why.clone());
    Field::Unclear(why)
}

struct Reader {
    marks: Option<Marks>,
    few: bool,
}

impl Reader {
    fn field(&self, s: &str, sum: bool) -> Field<Decimal> {
        if s.trim().is_empty() {
            return Field::Missing;
        }
        match money::read(s, self.marks, self.few && sum) {
            Ok(a) => Field::Read(a.value),
            Err(why) => Field::Unclear(why),
        }
    }

    fn quantity(&self, s: &str) -> Field<Decimal> {
        static UNIT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)\s*(?:hrs?|hours?|h|days?|pcs?|pieces?|units?|kg|x)\.?$").unwrap()
        });
        self.field(&UNIT.replace(s.trim(), ""), false)
    }

    /// The cells of a row, one for each column, even if spaces were lost
    fn fit(&self, row: &Row, columns: &[Column]) -> Option<Vec<String>> {
        if row.cells.len() == columns.len() {
            return Some(row.cells.clone());
        }
        // Only possible if the numbers are all at the end.
        if columns[0] != Column::Description
            || columns[1..]
                .iter()
                .any(|c| matches!(c, Column::Description | Column::Other))
        {
            return None;
        }
        let mut words: Vec<String> = Vec::new();
        let mut sign: Option<String> = None;
        for w in row.joined().split_whitespace() {
            if money::is_currency(w) {
                if let Some(last) = words.last_mut()
                    && w.len() == 3
                    && last.contains(|c: char| c.is_ascii_digit())
                    && sign.is_none()
                    && last.ends_with(|c: char| c.is_ascii_digit())
                    && !row.joined().contains(&format!("{w} {last}"))
                {
                    last.push_str(&format!(" {w}"));
                } else {
                    sign = Some(w.into());
                }
            } else if let Some(s) = sign.take() {
                words.push(format!("{s} {w}"));
            } else {
                words.push(w.into());
            }
        }
        let numbers = columns.len() - 1;
        if words.len() <= numbers {
            return None;
        }
        let tail = words.split_off(words.len() - numbers);
        let like_number =
            |w: &String| text::ascii_digits(w).contains(|c: char| c.is_ascii_digit() || c == '?');
        if !tail.iter().all(like_number) {
            return None;
        }
        let mut cells = vec![words.join(" ")];
        cells.extend(tail);
        Some(cells)
    }

    fn line(&self, row: &Row, columns: &[Column]) -> Option<Line> {
        let cells = self.fit(row, columns)?;
        let get = |c: Column| {
            columns
                .iter()
                .position(|x| *x == c)
                .map_or("", |i| cells[i].as_str())
        };
        let line = Line {
            row: row.number,
            description: get(Column::Description).to_string(),
            quantity: self.quantity(get(Column::Quantity)),
            price: self.field(get(Column::Price), false),
            amount: self.field(get(Column::Amount), true),
        };
        Some(line)
    }
}

/// Read the text of an invoice, as it stands on the page.
pub fn from_text(all: &str) -> Result<Invoice> {
    ensure!(all.len() <= LONGEST, "this text is too long for an invoice");
    static GAP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\t| {2,}").unwrap());
    let all = text::clean(all);
    let rows = all.lines().enumerate().filter_map(|(i, l)| {
        let l = l.replace('\u{a0}', " ");
        let l = l.trim();
        let rule = l.chars().all(|c| "|-:=_+ ".contains(c));
        let cells: Vec<String> = if l.contains('|') {
            l.trim_matches('|')
                .split('|')
                .map(|c| c.trim().into())
                .collect()
        } else {
            GAP.split(l).map(|c| c.trim().into()).collect()
        };
        (!rule).then_some(Row {
            number: i + 1,
            cells,
        })
    });
    read(&all, rows.collect())
}

/// Read an invoice from a table with commas, semicolons or tabs.
pub fn from_csv(all: &str) -> Result<Invoice> {
    ensure!(all.len() <= LONGEST, "this file is too long for an invoice");
    let all = text::clean(all);
    let mark = [';', '\t', ',']
        .into_iter()
        .find(|m| {
            all.lines()
                .any(|l| l.matches(*m).count() >= 2 && !l.contains(|c: char| c.is_ascii_digit()))
        })
        .unwrap_or(',');
    let mut table = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(mark as u8)
        .from_reader(all.as_bytes());
    let mut rows = Vec::new();
    for r in table.records() {
        let r = r?;
        let cells: Vec<String> = r.iter().map(|c| c.trim().into()).collect();
        if cells.iter().any(|c| !c.is_empty()) {
            rows.push(Row {
                number: r.position().map_or(0, |p| p.line() as usize),
                cells,
            });
        }
    }
    let shown: Vec<String> = rows.iter().map(Row::joined).collect();
    read(&shown.join("\n"), rows)
}

fn read(all: &str, rows: Vec<Row>) -> Result<Invoice> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:invoice|bill)[ \t]*(?:no|number|nr|id|#)?[ \t]*[.:#]*[ \t]*([A-Z]{0,6}[-/]?\d[\w/-]*)")
            .unwrap()
    });
    let mut issues = Vec::new();
    let currency = currency(all, &mut issues);
    let places = match &currency {
        Field::Read(c) => money::places(c),
        _ => None,
    };
    let reader = Reader {
        marks: money::marks(all),
        few: places.is_some_and(|p| p < 3),
    };

    let mut columns: Option<Vec<Column>> = None;
    let mut in_table = false;
    let mut lines: Vec<Line> = Vec::new();
    let mut sums: Vec<(Sum, Option<String>, Option<Field<Decimal>>)> = Vec::new();
    // The most decimals in any sum, for the check when the currency is unknown
    let mut finest = 0;
    for row in &rows {
        let joined = row.joined();
        if let Some(found) = heading(row) {
            let twice = [
                Column::Description,
                Column::Quantity,
                Column::Price,
                Column::Amount,
            ]
            .iter()
            .any(|c| found.iter().filter(|x| *x == c).count() > 1);
            if twice {
                issues.push(format!(
                    "row {}: two columns of the table have the same meaning, so its lines were not read",
                    row.number
                ));
            } else {
                in_table = true;
                columns = Some(found);
            }
        } else if let Some((kind, rate, value)) = summary(&joined).filter(|_| {
            // A row such as `Shipping 2 5.00 10.00` is an item, not a sum.
            let item = columns.as_ref().filter(|_| in_table);
            let item = item.and_then(|c| reader.line(row, c));
            !item.is_some_and(|l| l.quantity.get().is_some() && l.amount.get().is_some())
        }) {
            in_table = false;
            let value = value.map(|v| {
                if let Ok(a) = money::read(&v, reader.marks, reader.few) {
                    finest = finest.max(a.places);
                }
                reader.field(&v, true)
            });
            sums.push((kind, rate, value));
        } else if let (true, Some(columns)) = (in_table, &columns) {
            let digits = text::ascii_digits(&joined).contains(|c: char| c.is_ascii_digit());
            let full = row.cells.iter().filter(|c| !c.is_empty()).count();
            if full == 1
                && !digits
                && let Some(last) = lines.last_mut()
            {
                last.description = format!("{} {joined}", last.description);
                continue;
            }
            ensure!(
                lines.len() < MOST_LINES,
                "this invoice has too many lines, at most {MOST_LINES} are read"
            );
            let line = reader.line(row, columns).unwrap_or_else(|| {
                let why = || Field::Unclear("the row does not fit the table".to_string());
                Line {
                    row: row.number,
                    description: joined.clone(),
                    quantity: why(),
                    price: why(),
                    amount: why(),
                }
            });
            for (name, f) in [
                ("quantity", &line.quantity),
                ("price", &line.price),
                ("amount", &line.amount),
            ] {
                if let Field::Unclear(why) = f {
                    issues.push(format!("row {}: {name} unclear, {why}", row.number));
                }
            }
            if line.amount == Field::Missing {
                issues.push(format!("row {}: the amount is missing", row.number));
            }
            lines.push(line);
        } else if columns.is_some() {
            let money = joined
                .split_whitespace()
                .filter_map(|w| money::read(w, reader.marks, reader.few).ok())
                .any(|a| a.currency.is_some() || a.places == 2);
            if money {
                issues.push(format!(
                    "row {} was not understood: \"{}\"",
                    row.number,
                    text::clip(&joined, 100)
                ));
            }
        }
    }
    if lines.is_empty() {
        issues.push(
            "no line items were found. They need a table with headings such as Description and Amount"
                .into(),
        );
    }

    let paid = sums.iter().any(|s| s.0 == Sum::Paid);
    let pick = |kinds: &[Sum]| -> Vec<Field<Decimal>> {
        sums.iter()
            .filter(|s| kinds.contains(&s.0))
            .filter_map(|s| s.2.clone())
            .collect()
    };
    let subtotal = one("subtotal", &pick(&[Sum::Subtotal]), &mut issues);
    let shipping = one("shipping", &pick(&[Sum::Shipping]), &mut issues);
    let discount = match one("discount", &pick(&[Sum::Discount]), &mut issues) {
        Field::Read(d) => Field::Read(d.abs()?),
        other => other,
    };
    // After a payment, what is due is no longer the total.
    let totals: &[Sum] = if paid {
        &[Sum::Total]
    } else {
        &[Sum::Total, Sum::Due]
    };
    let total = one("total", &pick(totals), &mut issues);
    let taxes: Vec<_> = sums.iter().filter(|s| s.0 == Sum::Tax).collect();
    let mut tax = Field::Missing;
    for t in taxes.iter().filter_map(|t| t.2.as_ref()) {
        tax = match (tax, t) {
            (Field::Missing, t) => t.clone(),
            (Field::Read(a), Field::Read(b)) => Field::Read(a.plus(*b)?),
            (Field::Unclear(why), _) => Field::Unclear(why),
            (_, t) => t.clone(),
        };
    }
    let tax_rate = match taxes[..] {
        [(_, Some(rate), _)] => reader.field(rate, false),
        _ => Field::Missing,
    };
    for (name, f) in [
        ("subtotal", &subtotal),
        ("discount", &discount),
        ("shipping", &shipping),
        ("tax", &tax),
        ("total", &total),
    ] {
        if let Field::Unclear(why) = f
            && !issues.contains(why)
        {
            issues.push(format!("the {name} is unclear: {why}"));
        }
    }
    if total == Field::Missing {
        issues.push("no total was found".into());
    }
    if tax == Field::Missing && !taxes.is_empty() {
        issues.push("a tax is named, but not its amount".into());
    }

    let mut invoice = Invoice {
        number: find(all, &NUMBER).map_or(Field::Missing, Field::Read),
        date: invoice_date(all),
        currency,
        lines,
        subtotal,
        discount,
        shipping,
        tax,
        tax_rate,
        total,
        checks: Vec::new(),
        issues,
        adds_up: false,
    };
    invoice.check(places.unwrap_or(finest))?;
    Ok(invoice)
}

impl Invoice {
    fn check(&mut self, places: u32) -> Result<()> {
        let mut checks = Vec::new();
        // A product or a tax may be rounded in any way, but not further off
        // than half of the smallest coin.
        let half = Decimal::new(5, places + 1)?;
        let mut check = |what: String,
                         calculated: Option<Decimal>,
                         written: Option<Decimal>,
                         rounded: bool|
         -> Result<()> {
            let right = match (calculated, written) {
                (Some(a), Some(b)) => {
                    let off = a.minus(b)?.abs()?;
                    Some(off == Decimal::ZERO || (rounded && off <= half))
                }
                _ => None,
            };
            checks.push(Check {
                what,
                calculated,
                written,
                right,
            });
            Ok(())
        };
        let mut sum = (!self.lines.is_empty()).then_some(Decimal::ZERO);
        for l in &self.lines {
            if l.quantity != Field::Missing || l.price != Field::Missing {
                let product = match (l.quantity.get(), l.price.get()) {
                    (Some(q), Some(p)) => Some(q.times(p)?),
                    _ => None,
                };
                let what = format!("row {}: quantity times price", l.row);
                check(what, product, l.amount.get(), true)?;
            }
            sum = match (sum, l.amount.get()) {
                (Some(s), Some(a)) => Some(s.plus(a)?),
                _ => None,
            };
        }
        if self.subtotal != Field::Missing {
            check("sum of the lines".into(), sum, self.subtotal.get(), false)?;
        }
        let base = match self.subtotal {
            Field::Missing => sum,
            _ => self.subtotal.get(),
        };
        // What is not on the invoice counts as nothing, what is unclear does not.
        let or_zero = |f: &Field<Decimal>| match f {
            Field::Missing => Some(Decimal::ZERO),
            f => f.get(),
        };
        let after = match (base, or_zero(&self.discount)) {
            (Some(b), Some(d)) => Some(b.minus(d)?),
            _ => None,
        };
        if self.tax_rate != Field::Missing {
            let tax = match (after, self.tax_rate.get()) {
                (Some(a), Some(r)) => Some(a.times(r)?.times(Decimal::new(1, 2)?)?),
                _ => None,
            };
            check("tax from its rate".into(), tax, self.tax.get(), true)?;
        }
        let total = match (after, or_zero(&self.tax), or_zero(&self.shipping)) {
            (Some(a), Some(t), Some(s)) => Some(a.plus(t)?.plus(s)?),
            _ => None,
        };
        check("total".into(), total, self.total.get(), false)?;
        for c in &checks {
            if c.right == Some(false)
                && let (Some(a), Some(b)) = (c.calculated, c.written)
            {
                self.issues.push(format!(
                    "{}: calculated {}, but the invoice says {}",
                    c.what,
                    a.fixed(places),
                    b.fixed(places)
                ));
            }
        }
        self.adds_up = sum.is_some()
            && checks.iter().all(|c| c.right == Some(true))
            && !self.issues.iter().any(|i| i.contains("not understood"));
        self.checks = checks;
        Ok(())
    }

    /// The invoice as two sheets: the lines with formulas, and the checks.
    /// Formulas replace only values that were read and are right.
    pub fn sheets(&self) -> Result<Vec<Sheet>> {
        let head = |all: &[&str]| all.iter().map(|s| Cell::Heading(s.to_string())).collect();
        let shown = |f: &Field<Decimal>| match f {
            Field::Read(d) if d.digits() <= crate::sheet::MOST_DIGITS => Cell::Money(*d),
            Field::Read(d) => Cell::text(d.to_string()),
            Field::Missing => Cell::Empty,
            Field::Unclear(why) => Cell::text(format!("unclear: {why}")),
        };
        let name = |f: &Field<String>| match f {
            Field::Read(s) => s.clone(),
            Field::Missing => "missing".into(),
            Field::Unclear(why) => format!("unclear: {why}"),
        };
        let pair = |a: &str, b: String| vec![Cell::text(a), Cell::text(b)];
        let mut rows = vec![
            pair("Invoice", name(&self.number)),
            pair("Date", name(&self.date)),
            pair("Currency", name(&self.currency)),
            vec![],
            head(&["Description", "Quantity", "Unit price", "Amount"]),
        ];
        let first = rows.len() + 1;
        for l in &self.lines {
            let r = rows.len() + 1;
            let exact = match (l.quantity.get(), l.price.get(), l.amount.get()) {
                (Some(q), Some(p), Some(a)) => q.times(p)? == a,
                _ => false,
            };
            let quantity = match l.quantity.get() {
                Some(d) if d.digits() <= crate::sheet::MOST_DIGITS => Cell::Number(d),
                _ => shown(&l.quantity),
            };
            let amount = match l.amount.get() {
                Some(a) if exact && a.digits() <= crate::sheet::MOST_DIGITS => {
                    Cell::formula(&format!("B{r}*C{r}"), a)?
                }
                _ => shown(&l.amount),
            };
            rows.push(vec![
                Cell::text(&l.description),
                quantity,
                shown(&l.price),
                amount,
            ]);
        }
        let last = rows.len();
        let line = |label: &str, c: Cell| vec![Cell::text(label), Cell::Empty, Cell::Empty, c];
        if self.adds_up
            && let Some(total) = self.total.get()
        {
            let mut sum = Decimal::ZERO;
            for l in &self.lines {
                sum = sum.plus(l.amount.get().unwrap_or(Decimal::ZERO))?;
            }
            let s = rows.len() + 1;
            rows.push(line(
                "Subtotal",
                Cell::formula(&format!("SUM(D{first}:D{last})"), sum)?,
            ));
            rows.push(line("Discount", shown(&self.discount)));
            rows.push(line("Tax", shown(&self.tax)));
            rows.push(line("Shipping", shown(&self.shipping)));
            let all = format!("D{s}-D{}+D{}+D{}", s + 1, s + 2, s + 3);
            rows.push(line("Total", Cell::formula(&all, total)?));
        } else {
            for (label, f) in [
                ("Subtotal", &self.subtotal),
                ("Discount", &self.discount),
                ("Tax", &self.tax),
                ("Shipping", &self.shipping),
                ("Total", &self.total),
            ] {
                rows.push(line(label, shown(f)));
            }
            rows.push(vec![Cell::text(
                "This invoice does not add up or could not be read completely. See the sheet Checks",
            )]);
        }
        let number = |d: Option<Decimal>| d.map_or(Cell::Empty, |d| shown(&Field::Read(d)));
        let mut checks = vec![head(&["Check", "Calculated", "On the invoice", "Right"])];
        for c in &self.checks {
            checks.push(vec![
                Cell::text(&c.what),
                number(c.calculated),
                number(c.written),
                c.right.map_or(Cell::text("cannot be checked"), Cell::Yes),
            ]);
        }
        checks.push(vec![]);
        checks.extend(self.issues.iter().map(|i| vec![Cell::text(i)]));
        Ok(vec![
            Sheet {
                name: "Invoice".into(),
                rows,
            },
            Sheet {
                name: "Checks".into(),
                rows: checks,
            },
        ])
    }
}

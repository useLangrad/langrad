//! Amounts as people write them: `$1,234.50`, `1.234,50 €`, `৳১,২০,০০০`.
//! What can be read in two ways is refused, not guessed.

use crate::{decimal::Decimal, text};

/// Currencies and their decimals
const CURRENCIES: [(&str, u32); 36] = [
    ("AED", 2),
    ("ARS", 2),
    ("AUD", 2),
    ("BDT", 2),
    ("BHD", 3),
    ("BRL", 2),
    ("CAD", 2),
    ("CHF", 2),
    ("CNY", 2),
    ("CZK", 2),
    ("DKK", 2),
    ("EGP", 2),
    ("EUR", 2),
    ("GBP", 2),
    ("HKD", 2),
    ("HUF", 2),
    ("IDR", 2),
    ("ILS", 2),
    ("INR", 2),
    ("JPY", 0),
    ("KRW", 0),
    ("KWD", 3),
    ("LKR", 2),
    ("MXN", 2),
    ("MYR", 2),
    ("NOK", 2),
    ("NPR", 2),
    ("NZD", 2),
    ("PKR", 2),
    ("PLN", 2),
    ("SAR", 2),
    ("SEK", 2),
    ("SGD", 2),
    ("THB", 2),
    ("USD", 2),
    ("ZAR", 2),
];

const SIGNS: [(&str, &str); 7] = [
    ("US$", "USD"),
    ("€", "EUR"),
    ("£", "GBP"),
    ("৳", "BDT"),
    ("₹", "INR"),
    // Several countries use these two.
    ("$", "$"),
    ("¥", "¥"),
];

/// How many decimals a currency has, if it is known here
pub fn places(code: &str) -> Option<u32> {
    CURRENCIES.iter().find(|c| c.0 == code).map(|c| c.1)
}

/// Whether `code` is one of the currencies that `sign`, if it is `$`, can mean
pub(crate) fn dollars(sign: &str, code: &str) -> bool {
    sign == "$" && ["USD", "AUD", "CAD", "NZD", "SGD", "HKD"].contains(&code)
}

/// Which sign stands before the decimals
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marks {
    Point,
    Comma,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Amount {
    pub value: Decimal,
    /// How many decimals were written
    pub places: u32,
    /// A code such as EUR, or `$` or `¥` if the text does not say which
    pub currency: Option<String>,
}

/// The currency at the start or the end of a text, and the rest
fn currency(s: &str) -> (Option<String>, &str) {
    for (sign, code) in SIGNS {
        if let Some(rest) = s.strip_prefix(sign).or(s.strip_suffix(sign)) {
            return (Some(code.into()), rest.trim());
        }
    }
    for (code, _) in CURRENCIES {
        if let Some(rest) = s.strip_prefix(code).or(s.strip_suffix(code)) {
            return (Some(code.into()), rest.trim());
        }
    }
    (None, s)
}

/// Whether the text is nothing but a currency
pub fn is_currency(s: &str) -> bool {
    matches!(currency(s), (Some(_), ""))
}

/// Groups of three, or of two before the last three as in 1,20,000
fn grouped(s: &str, mark: char) -> bool {
    let parts: Vec<&str> = s.split(mark).collect();
    let (first, rest) = parts.split_first().expect("split gives at least one");
    let Some((last, middle)) = rest.split_last() else {
        return true;
    };
    let all = |n: usize| middle.iter().all(|p| p.len() == n);
    last.len() == 3
        && ((all(3) && (1..=3).contains(&first.len()))
            || (all(2) && (1..=2).contains(&first.len())))
}

/// The digits with a plain point, and the decimal mark if the text shows it
fn plain(s: &str, marks: Option<Marks>, few: bool) -> Result<(String, Option<Marks>), String> {
    let bad = || format!("\"{}\" is not a number", text::clip(s, 40));
    if !s.starts_with(|c: char| c.is_ascii_digit())
        || !s.ends_with(|c: char| c.is_ascii_digit())
        || !s.chars().all(|c| c.is_ascii_digit() || ".,' ".contains(c))
    {
        return Err(bad());
    }
    let last = s.rfind(['.', ',']);
    let mark = last.map(|i| s.as_bytes()[i] as char);
    let decimal = |m: char| if m == '.' { Marks::Point } else { Marks::Comma };
    let (whole, part, shown) = match (last, mark) {
        (Some(i), Some(m)) => {
            let (a, b) = (&s[..i], &s[i + 1..]);
            let other = if m == '.' { ',' } else { '.' };
            let once = !a.contains(m);
            let opposite = decimal(other);
            if a.contains(other) {
                if !once {
                    return Err(bad());
                }
                (a, b, Some(decimal(m)))
            } else if !once {
                (s, "", Some(opposite))
            } else if b.len() != 3 || a == "0" || a.len() > 3 {
                (a, b, Some(decimal(m)))
            } else if let Some(known) = marks {
                if known == decimal(m) {
                    (a, b, None)
                } else {
                    (s, "", None)
                }
            } else if few {
                (s, "", None)
            } else {
                return Err(format!("\"{s}\" can be read in two ways"));
            }
        }
        _ => (s, "", None),
    };
    if let (Some(a), Some(b)) = (marks, shown)
        && a != b
    {
        return Err(format!(
            "\"{s}\" is written differently from the other numbers"
        ));
    }
    let used: Vec<char> = ['.', ',', '\'', ' ']
        .into_iter()
        .filter(|c| whole.contains(*c))
        .collect();
    let good = match used[..] {
        [] => true,
        [c] => grouped(whole, c),
        _ => false,
    };
    if !good || part.contains(['\'', ' ']) {
        return Err(bad());
    }
    let digits: String = whole.chars().filter(char::is_ascii_digit).collect();
    let point = if part.is_empty() { "" } else { "." };
    Ok((format!("{digits}{point}{part}"), shown))
}

/// Read one amount. `marks` is how the rest of the document writes decimals.
/// `few` says that three decimals are impossible, as in a sum of dollars.
pub fn read(written: &str, marks: Option<Marks>, few: bool) -> Result<Amount, String> {
    let s = text::ascii_digits(&text::clean(written))
        .replace(['\u{a0}', '\u{202f}', '\u{2009}'], " ")
        .replace('−', "-")
        .replace('’', "'");
    let mut s = s.trim();
    let mut negative = false;
    let mut found: Option<String> = None;
    for _ in 0..3 {
        let inner = s.strip_prefix('(').and_then(|x| x.strip_suffix(')'));
        if let Some(rest) = inner.or(s.strip_prefix('-')) {
            if negative {
                return Err(format!("\"{}\" is not a number", text::clip(written, 40)));
            }
            (s, negative) = (rest.trim(), true);
        }
        let (code, rest) = currency(s);
        match (&found, &code) {
            (Some(a), Some(b)) if dollars(a, b) => found = code,
            (Some(a), Some(b)) if a != b && !dollars(b, a) => {
                return Err(format!(
                    "\"{}\" names two currencies",
                    text::clip(written, 40)
                ));
            }
            (None, Some(_)) => found = code,
            _ => {}
        }
        s = rest;
    }
    let (digits, _) = plain(s, marks, few)?;
    let value = Decimal::parse(&digits).map_err(|e| e.to_string())?;
    let value = if negative {
        value.negative()
    } else {
        Ok(value)
    };
    Ok(Amount {
        value: value.map_err(|e| e.to_string())?,
        places: digits.split_once('.').map_or(0, |p| p.1.len() as u32),
        currency: found,
    })
}

/// How a document writes decimals, from its sums with two of them. None if it
/// does not show it, or shows both.
pub fn marks(all: &str) -> Option<Marks> {
    let mut seen = None;
    for word in text::ascii_digits(all).split_whitespace() {
        let word = word.trim_matches(|c: char| !c.is_ascii_digit());
        let two = word.len() > 3 && [b'.', b','].contains(&word.as_bytes()[word.len() - 3]);
        let Ok((_, Some(m))) = plain(word, None, false) else {
            continue;
        };
        if two && seen.is_some_and(|s| s != m) {
            return None;
        }
        if two {
            seen = Some(m);
        }
    }
    seen
}

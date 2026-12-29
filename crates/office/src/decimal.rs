//! Exact decimal numbers. Nothing is ever rounded unless asked for.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{cmp::Ordering, fmt};

const MOST_PLACES: u32 = 28;
const TOO_BIG: &str = "this number is too large or too precise to calculate exactly";

/// `units` divided by ten to the power of `places`, always in the shortest form
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Decimal {
    units: i128,
    places: u32,
}

fn ten(power: u32) -> Result<i128> {
    10i128.checked_pow(power).context(TOO_BIG)
}

/// Divide, rounding halves away from zero
fn divide(a: i128, b: i128) -> Result<i128> {
    let (q, r) = (a.checked_div(b).context(TOO_BIG)?, a % b);
    let up = r.unsigned_abs() >= b.unsigned_abs() - r.unsigned_abs();
    let away = if (a < 0) == (b < 0) { 1 } else { -1 };
    Ok(if r != 0 && up { q + away } else { q })
}

impl Decimal {
    pub const ZERO: Self = Self {
        units: 0,
        places: 0,
    };

    pub fn new(mut units: i128, mut places: u32) -> Result<Self> {
        while places > 0 && units % 10 == 0 {
            units /= 10;
            places -= 1;
        }
        ensure!(places <= MOST_PLACES, TOO_BIG);
        Ok(Self { units, places })
    }

    pub fn whole(n: i64) -> Self {
        Self {
            units: n.into(),
            places: 0,
        }
    }

    /// Reads `-12.50`: digits, one point, no other signs.
    pub fn parse(text: &str) -> Result<Self> {
        let bare = text.strip_prefix('-').unwrap_or(text);
        let (a, b) = bare.split_once('.').unwrap_or((bare, ""));
        let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
        ensure!(
            !a.is_empty() && !bare.ends_with('.') && digits(a) && digits(b),
            "this is not a plain number such as 12.50"
        );
        ensure!(a.len() + b.len() <= 60, TOO_BIG);
        let units: i128 = format!("{a}{b}").parse().ok().context(TOO_BIG)?;
        let sign = if bare.len() < text.len() { -1 } else { 1 };
        Self::new(units * sign, b.len() as u32)
    }

    fn at(self, places: u32) -> Result<i128> {
        self.units
            .checked_mul(ten(places - self.places)?)
            .context(TOO_BIG)
    }

    pub fn plus(self, o: Self) -> Result<Self> {
        let p = self.places.max(o.places);
        let sum = self.at(p)?.checked_add(o.at(p)?).context(TOO_BIG)?;
        Self::new(sum, p)
    }

    pub fn minus(self, o: Self) -> Result<Self> {
        self.plus(o.negative()?)
    }

    pub fn negative(self) -> Result<Self> {
        Self::new(self.units.checked_neg().context(TOO_BIG)?, self.places)
    }

    pub fn abs(self) -> Result<Self> {
        if self.units < 0 {
            self.negative()
        } else {
            Ok(self)
        }
    }

    pub fn times(self, o: Self) -> Result<Self> {
        let units = self.units.checked_mul(o.units).context(TOO_BIG)?;
        Self::new(units, self.places + o.places)
    }

    /// The quotient with `places` decimals, halves rounded away from zero
    pub fn over(self, o: Self, places: u32) -> Result<Self> {
        ensure!(o.units != 0, "cannot divide by zero");
        let (mut a, mut b) = (self.units, o.units);
        let up = places + o.places;
        if up >= self.places {
            a = a.checked_mul(ten(up - self.places)?).context(TOO_BIG)?;
        } else {
            b = b.checked_mul(ten(self.places - up)?).context(TOO_BIG)?;
        }
        Self::new(divide(a, b)?, places)
    }

    /// Halves are rounded away from zero, as spreadsheets do.
    pub fn round(self, places: u32) -> Result<Self> {
        if self.places <= places {
            return Ok(self);
        }
        Self::new(divide(self.units, ten(self.places - places)?)?, places)
    }

    pub fn sign(self) -> i128 {
        self.units.signum()
    }

    /// How many digits count, for programs that keep only a limited number
    pub fn digits(self) -> usize {
        let mut n = self.units.unsigned_abs();
        while n > 0 && n.is_multiple_of(10) {
            n /= 10;
        }
        n.to_string().len()
    }

    /// With at least this many decimals: `5` becomes `5.00`
    pub fn fixed(self, places: u32) -> String {
        let mut s = self.to_string();
        if self.places < places {
            if self.places == 0 {
                s.push('.');
            }
            s.push_str(&"0".repeat((places - self.places) as usize));
        }
        s
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let sign = if self.units < 0 { "-" } else { "" };
        let places = self.places as usize;
        let all = format!("{:0>w$}", self.units.unsigned_abs(), w = places + 1);
        let (a, b) = all.split_at(all.len() - places);
        let point = if places > 0 { "." } else { "" };
        write!(f, "{sign}{a}{point}{b}")
    }
}

impl Ord for Decimal {
    fn cmp(&self, o: &Self) -> Ordering {
        // The part after the point always fits when it is written out in full.
        let parts = |d: &Self| {
            let one = 10i128.pow(d.places);
            let rest = d.units.rem_euclid(one) * 10i128.pow(MOST_PLACES - d.places);
            (d.units.div_euclid(one), rest)
        };
        parts(self).cmp(&parts(o))
    }
}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Serialize for Decimal {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Decimal {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

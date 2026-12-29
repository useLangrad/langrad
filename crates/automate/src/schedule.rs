//! When a schedule is due. Time zones come from the database built into the
//! program, so the rules are the same on every computer.
//!
//! When clocks go forward, a time that does not exist that day is moved
//! forward by as much as the clocks (02:30 becomes 03:30). When clocks go
//! back, a time that comes twice counts the first time only. Every day, week
//! or month therefore has exactly one occurrence.

use anyhow::{Context, Result, ensure};
use jiff::{
    Timestamp,
    civil::{Date, Time, Weekday},
    tz::{TimeZone, TimeZoneDatabase},
};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// Most missed occurrences that can be caught up on
pub const MOST_LATE: usize = 24;
/// Further back, missed occurrences are not counted.
const LONGEST_DAYS: i64 = 3660;
const DAY: i64 = 24 * 60 * 60;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    /// Such as `Europe/Berlin`
    pub time_zone: String,
    pub every: Every,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Every {
    /// Times are written as `07:30`
    Day {
        at: String,
    },
    Week {
        days: Vec<Day>,
        at: String,
    },
    /// In a month without this day, its last day
    Month {
        day: i8,
        at: String,
    },
    /// Real time that passes, whatever the clocks show
    Minutes(i64),
    /// A single time. Dates are written as `2026-10-25`.
    Once {
        date: String,
        at: String,
    },
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Day {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl From<Day> for Weekday {
    fn from(day: Day) -> Self {
        match day {
            Day::Monday => Self::Monday,
            Day::Tuesday => Self::Tuesday,
            Day::Wednesday => Self::Wednesday,
            Day::Thursday => Self::Thursday,
            Day::Friday => Self::Friday,
            Day::Saturday => Self::Saturday,
            Day::Sunday => Self::Sunday,
        }
    }
}

/// One intended occurrence. The name stays the same however often it is
/// computed.
#[derive(Clone, Debug, PartialEq)]
pub struct Occurrence {
    pub due: i64,
    pub name: String,
}

#[derive(Default, Debug, PartialEq)]
pub struct Due {
    pub count: usize,
    /// The last of them, oldest first, at most [`MOST_LATE`]
    pub newest: Vec<Occurrence>,
}

fn zone(name: &str) -> Result<TimeZone> {
    static BUNDLED: OnceLock<TimeZoneDatabase> = OnceLock::new();
    BUNDLED
        .get_or_init(TimeZoneDatabase::bundled)
        .get(name)
        .ok()
        .with_context(|| {
            format!("there is no time zone {name:?}; write it as in Europe/Berlin or UTC")
        })
}

fn clock(at: &str) -> Result<Time> {
    let part = |s: &str| {
        (s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    at.split_once(':')
        .and_then(|(h, m)| Time::new(part(h)?, part(m)?, 0, 0).ok())
        .with_context(|| format!("{at:?} is not a time; write it as in 07:30"))
}

impl Schedule {
    pub fn check(&self) -> Result<()> {
        zone(&self.time_zone)?;
        match &self.every {
            Every::Day { at } => clock(at).map(|_| ()),
            Every::Week { days, at } => {
                ensure!(!days.is_empty(), "choose at least one day of the week");
                clock(at).map(|_| ())
            }
            Every::Month { day, at } => {
                ensure!((1..=31).contains(day), "a day of the month is 1 to 31");
                clock(at).map(|_| ())
            }
            Every::Minutes(n) => {
                ensure!(
                    (5..=7 * 24 * 60).contains(n),
                    "choose from 5 minutes to 7 days (10080 minutes)"
                );
                Ok(())
            }
            Every::Once { date, at } => {
                clock(at)?;
                day(date).map(|_| ())
            }
        }
    }

    fn on(&self, date: Date, at: Time, zone: &TimeZone) -> Result<Occurrence> {
        let local = date.to_datetime(at);
        let due = zone.to_ambiguous_timestamp(local).compatible()?.as_second();
        Ok(Occurrence {
            due,
            name: format!("{}[{}]", local.strftime("%Y-%m-%dT%H:%M"), self.time_zone),
        })
    }

    fn falls_on(&self, date: Date) -> bool {
        match &self.every {
            Every::Week { days, .. } => days.iter().any(|d| Weekday::from(*d) == date.weekday()),
            Every::Month { day, .. } => date.day() == (*day).min(date.days_in_month()),
            _ => true,
        }
    }

    /// Everything due after `after` and not later than `until`.
    pub fn due(&self, after: i64, until: i64) -> Result<Due> {
        let mut due = Due::default();
        if until <= after {
            return Ok(due);
        }
        let zone = zone(&self.time_zone)?;
        let at = match &self.every {
            Every::Minutes(n) => {
                let step = n * 60;
                let (from, to) = (after.div_euclid(step), until.div_euclid(step));
                due.count = usize::try_from(to - from)?;
                let first = (from + 1).max(to + 1 - MOST_LATE as i64);
                due.newest = (first..=to)
                    .map(|k| Occurrence {
                        due: k * step,
                        name: format!("{n}min:{}", k * step),
                    })
                    .collect();
                return Ok(due);
            }
            Every::Once { date, at } => {
                let one = self.on(day(date)?, clock(at)?, &zone)?;
                if after < one.due && one.due <= until {
                    due.count = 1;
                    due.newest.push(one);
                }
                return Ok(due);
            }
            Every::Day { at } | Every::Week { at, .. } | Every::Month { at, .. } => clock(at)?,
        };
        let after = after.max(until - LONGEST_DAYS * DAY);
        // A day more on both sides, because of times moved by the clocks.
        let local = |t: i64| anyhow::Ok(zone.to_datetime(Timestamp::from_second(t)?).date());
        let mut date = local(after - DAY)?;
        let last = local(until + DAY)?;
        let mut before = None;
        while date <= last {
            if self.falls_on(date) {
                let one = self.on(date, at, &zone)?;
                // The same moment twice: a zone left out a whole day.
                if after < one.due && one.due <= until && before != Some(one.due) {
                    before = Some(one.due);
                    due.count += 1;
                    if due.newest.len() == MOST_LATE {
                        due.newest.remove(0);
                    }
                    due.newest.push(one);
                }
            }
            date = date.tomorrow()?;
        }
        Ok(due)
    }

    /// The first occurrence after a moment, if there is one.
    pub fn next(&self, after: i64) -> Result<Option<Occurrence>> {
        if let Every::Once { date, at } = &self.every {
            let one = self.on(day(date)?, clock(at)?, &zone(&self.time_zone)?)?;
            return Ok((one.due > after).then_some(one));
        }
        // No kind of schedule has more than 33 days between two occurrences,
        // and none has more than `MOST_LATE` in the first of these steps.
        for days in [1, 8, 23, 33] {
            let mut until = after + days * DAY;
            if let Every::Minutes(n) = self.every {
                until = after + n * 60;
            }
            if let Some(one) = self.due(after, until)?.newest.into_iter().next() {
                return Ok(Some(one));
            }
        }
        Ok(None)
    }
}

fn day(date: &str) -> Result<Date> {
    (date.len() == 10)
        .then(|| date.parse().ok())
        .flatten()
        .filter(|d: &Date| (2000..2200).contains(&d.year()))
        .with_context(|| format!("{date:?} is not a date; write it as in 2026-10-25"))
}

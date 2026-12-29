//! Days and times, without guessing.

/// Days since 1 January 1970, if there is such a day
pub fn days(year: i64, month: i64, day: i64) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let longest = match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1..=9999).contains(&year) || !(1..=longest).contains(&day) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    Some(era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468)
}

/// Year, month and day
pub fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, doy - (153 * mp + 2) / 5 + 1)
}

/// `2026-03-12 09:30 UTC`
pub fn shown(time: i64) -> String {
    let (y, m, d) = civil(time.div_euclid(86_400));
    let s = time.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        s / 3600,
        s / 60 % 60
    )
}

fn number(s: &str, width: usize) -> Option<i64> {
    (s.len() == width && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

fn day(text: &str) -> Option<i64> {
    let mut p = text.split('-');
    let d = days(
        number(p.next()?, 4)?,
        number(p.next()?, 2)?,
        number(p.next()?, 2)?,
    )?;
    p.next().is_none().then_some(d)
}

/// Seconds since 1970 from `2026-03-12T09:30:00Z`, `2026-03-12 09:30 UTC` or
/// `2026-03-12T09:30+06:00`. A day alone means its start. A time without a
/// zone is refused, because it could be hours off.
pub fn time(text: &str) -> Option<i64> {
    let text = text.trim();
    let Some((date, clock)) = text.split_once(['T', ' ']) else {
        return Some(day(text)? * 86_400);
    };
    let clock = clock.replace(' ', "");
    let (clock, shift) = if let Some(c) = clock.strip_suffix('Z').or(clock.strip_suffix("UTC")) {
        (c, 0)
    } else {
        let (c, zone) = clock.split_at(clock.find(['+', '-'])?);
        let (h, m) = zone[1..].split_once(':')?;
        let s = number(h, 2).filter(|h| *h < 15)? * 3600 + number(m, 2).filter(|m| *m < 60)? * 60;
        (c, if zone.starts_with('-') { -s } else { s })
    };
    let mut p = clock.split(':');
    let h = number(p.next()?, 2).filter(|h| *h < 24)?;
    let m = number(p.next()?, 2).filter(|m| *m < 60)?;
    let s = match p.next() {
        Some(s) => number(s.split('.').next()?, 2).filter(|s| *s < 60)?,
        None => 0,
    };
    p.next()
        .is_none()
        .then_some(day(date)? * 86_400 + h * 3600 + m * 60 + s - shift)
}

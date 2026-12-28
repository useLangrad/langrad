/// Reads "12.50" as 1250 cents.
pub fn parse_cents(text: &str) -> Option<u64> {
    let (whole, part) = text.split_once('.').unwrap_or((text, "0"));
    let whole: u64 = whole.parse().ok()?;
    let cents: u64 = format!("{part:0<2}").parse().ok()?;
    (part.len() <= 2).then_some(whole * 100 + cents)
}

/// Takes `percent` off, rounding the discount down.
pub fn discounted(cents: u64, percent: u64) -> u64 {
    cents - cents * percent.min(100) / 100
}

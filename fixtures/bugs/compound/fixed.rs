/// Balance after adding `percent` interest once per year for `years` years.
pub fn compound(start: f64, percent: f64, years: u32) -> f64 {
    let mut total = start;
    for _ in 0..years {
        total += total * percent / 100.0;
    }
    total
}

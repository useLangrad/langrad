/// Largest value, or `None` if there are no values.
pub fn largest(v: &[i32]) -> Option<i32> {
    let mut best = *v.first()?;
    for x in v {
        if *x > best {
            best = *x;
        }
    }
    Some(best)
}

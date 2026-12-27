/// Remove duplicates, keeping the first occurrence of each value in order.
pub fn dedup(v: &[i32]) -> Vec<i32> {
    let mut out = Vec::new();
    for x in v {
        if out.last() != Some(x) {
            out.push(*x);
        }
    }
    out
}

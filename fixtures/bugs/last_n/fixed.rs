/// The last `n` items, or the whole slice if it is shorter.
pub fn last_n(items: &[i32], n: usize) -> &[i32] {
    let start = items.len().saturating_sub(n);
    &items[start..]
}

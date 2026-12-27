/// Sum of all integers from `a` to `b`, including both ends.
pub fn sum_inclusive(a: i64, b: i64) -> i64 {
    let mut total = 0;
    for n in a..=b {
        total += n;
    }
    total
}

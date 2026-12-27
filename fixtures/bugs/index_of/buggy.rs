/// Position of the first match.
pub fn index_of(v: &[&str], want: &str) -> Option<usize> {
    for (i, s) in v.iter().enumerate() {
        if *s == want {
            return Some(i + 1);
        }
    }
    None
}

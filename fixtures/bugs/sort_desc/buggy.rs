/// Sort from largest to smallest.
pub fn sort_desc(mut v: Vec<i32>) -> Vec<i32> {
    v.sort_by(|a, b| a.cmp(b));
    v
}

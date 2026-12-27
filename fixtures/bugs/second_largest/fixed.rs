/// Second largest distinct value.
pub fn second_largest(v: &[i32]) -> Option<i32> {
    let max = *v.iter().max()?;
    v.iter().copied().filter(|x| *x != max).max()
}

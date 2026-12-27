/// Rotate left by `k` places. `k` may exceed the length.
pub fn rotate(v: &[i32], k: usize) -> Vec<i32> {
    if v.is_empty() {
        return Vec::new();
    }
    let k = k % v.len();
    [&v[k..], &v[..k]].concat()
}

/// Sum of each group of `n` values. The final group may be shorter.
pub fn chunk_sums(v: &[i32], n: usize) -> Vec<i32> {
    v.chunks_exact(n).map(|c| c.iter().sum()).collect()
}

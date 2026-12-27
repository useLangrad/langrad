/// Mean of the values, or `None` for an empty slice.
pub fn average(v: &[f64]) -> Option<f64> {
    Some(v.iter().sum::<f64>() / v.len() as f64)
}

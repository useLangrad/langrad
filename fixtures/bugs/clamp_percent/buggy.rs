/// Limit a value to the range 0 to 100.
pub fn clamp_percent(v: i32) -> i32 {
    v.min(0).max(100)
}

/// Whether half-open ranges [a0, a1) and [b0, b1) share any point.
pub fn overlap(a: (i32, i32), b: (i32, i32)) -> bool {
    a.0 <= b.1 && b.0 <= a.1
}

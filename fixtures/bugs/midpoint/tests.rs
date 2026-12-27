#[test]
fn visible() {
    assert_eq!(midpoint(u32::MAX, u32::MAX), u32::MAX);
}

#[test]
fn hidden() {
    assert_eq!(midpoint(1, 4), 2);
    assert_eq!(midpoint(u32::MAX, 1), 2147483648);
    assert_eq!(midpoint(0, 0), 0);
}

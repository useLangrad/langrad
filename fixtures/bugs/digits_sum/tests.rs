#[test]
fn visible() {
    assert_eq!(digit_sum(123), 6);
}

#[test]
fn hidden() {
    assert_eq!(digit_sum(0), 0);
    assert_eq!(digit_sum(9), 9);
    assert_eq!(digit_sum(1000), 1);
}

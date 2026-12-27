#[test]
fn visible() {
    assert_eq!(gcd(12, 18), 6);
}

#[test]
fn hidden() {
    assert_eq!(gcd(5, 0), 5);
    assert_eq!(gcd(0, 5), 5);
    assert_eq!(gcd(17, 4), 1);
    assert_eq!(gcd(100, 75), 25);
}

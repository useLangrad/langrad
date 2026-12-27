#[test]
fn visible() {
    assert_eq!(is_prime(9), false);
}

#[test]
fn hidden() {
    assert_eq!(is_prime(1), false);
    assert_eq!(is_prime(2), true);
    assert_eq!(is_prime(25), false);
    assert_eq!(is_prime(97), true);
    assert_eq!(is_prime(4), false);
}

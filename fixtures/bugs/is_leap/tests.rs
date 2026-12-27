#[test]
fn visible() {
    assert_eq!(is_leap(2000), true);
}

#[test]
fn hidden() {
    assert_eq!(is_leap(1900), false);
    assert_eq!(is_leap(2024), true);
    assert_eq!(is_leap(2023), false);
    assert_eq!(is_leap(2400), true);
}

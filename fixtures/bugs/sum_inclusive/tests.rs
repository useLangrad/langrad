#[test]
fn visible() {
    assert_eq!(sum_inclusive(1, 3), 6);
}

#[test]
fn hidden() {
    assert_eq!(sum_inclusive(5, 5), 5);
    assert_eq!(sum_inclusive(-2, 2), 0);
    assert_eq!(sum_inclusive(3, 1), 0);
}

#[test]
fn visible() {
    assert_eq!(overlap((0, 5), (5, 9)), false);
}

#[test]
fn hidden() {
    assert_eq!(overlap((0, 5), (4, 9)), true);
    assert_eq!(overlap((4, 9), (0, 5)), true);
    assert_eq!(overlap((0, 1), (2, 3)), false);
    assert_eq!(overlap((0, 9), (3, 4)), true);
}

#[test]
fn visible() {
    assert_eq!(find(&[1, 3, 5], 0), None);
}

#[test]
fn hidden() {
    assert_eq!(find(&[1, 3, 5, 7], 3), Some(1));
    assert_eq!(find(&[2, 4], 2), Some(0));
    assert_eq!(find(&[1, 2, 3, 4, 5], 4), Some(3));
    assert_eq!(find(&[], 1), None);
}

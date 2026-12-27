#[test]
fn visible() {
    assert_eq!(compound(100.0, 50.0, 2), 225.0);
}

#[test]
fn hidden() {
    assert_eq!(compound(100.0, 10.0, 0), 100.0);
    assert_eq!(compound(8.0, 50.0, 3), 27.0);
}

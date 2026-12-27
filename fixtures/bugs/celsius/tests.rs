#[test]
fn visible() {
    assert_eq!(celsius(212.0), 100.0);
}

#[test]
fn hidden() {
    assert_eq!(celsius(32.0), 0.0);
    assert_eq!(celsius(-40.0), -40.0);
}

#[test]
fn visible() {
    assert_eq!(clamp_percent(50), 50);
}

#[test]
fn hidden() {
    assert_eq!(clamp_percent(-1), 0);
    assert_eq!(clamp_percent(101), 100);
    assert_eq!(clamp_percent(100), 100);
}

#[test]
fn visible() {
    assert_eq!(average(&[]), None);
}

#[test]
fn hidden() {
    assert_eq!(average(&[1.0, 3.0]), Some(2.0));
    assert_eq!(average(&[4.0]), Some(4.0));
}

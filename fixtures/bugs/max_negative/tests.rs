#[test]
fn visible() {
    assert_eq!(largest(&[-5, -2]), Some(-2));
}

#[test]
fn hidden() {
    assert_eq!(largest(&[]), None);
    assert_eq!(largest(&[1, 9, 3]), Some(9));
    assert_eq!(largest(&[i32::MIN]), Some(i32::MIN));
}

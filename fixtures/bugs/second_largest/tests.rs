#[test]
fn visible() {
    assert_eq!(second_largest(&[1, 5, 5, 3]), Some(3));
}

#[test]
fn hidden() {
    assert_eq!(second_largest(&[2, 2]), None);
    assert_eq!(second_largest(&[]), None);
    assert_eq!(second_largest(&[-1, -2]), Some(-2));
}

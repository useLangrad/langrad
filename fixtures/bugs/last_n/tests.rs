#[test]
fn visible() {
    assert_eq!(last_n(&[1, 2], 5), &[1, 2]);
}

#[test]
fn hidden() {
    assert_eq!(last_n(&[1, 2, 3], 2), &[2, 3]);
    assert_eq!(last_n(&[], 1), &[] as &[i32]);
    assert_eq!(last_n(&[1], 0), &[] as &[i32]);
}

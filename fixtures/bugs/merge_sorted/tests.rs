#[test]
fn visible() {
    assert_eq!(merge(&[1], &[2, 3]), vec![1, 2, 3]);
}

#[test]
fn hidden() {
    assert_eq!(merge(&[1, 4], &[2]), vec![1, 2, 4]);
    assert_eq!(merge(&[], &[1]), vec![1]);
    assert_eq!(merge(&[], &[]), Vec::<i32>::new());
}

#[test]
fn visible() {
    assert_eq!(dedup(&[1, 2, 1]), vec![1, 2]);
}

#[test]
fn hidden() {
    assert_eq!(dedup(&[3, 3, 3]), vec![3]);
    assert_eq!(dedup(&[]), Vec::<i32>::new());
    assert_eq!(dedup(&[2, 1, 2, 3, 1]), vec![2, 1, 3]);
}

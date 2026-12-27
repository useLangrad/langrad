#[test]
fn visible() {
    assert_eq!(rotate(&[1, 2, 3], 4), vec![2, 3, 1]);
}

#[test]
fn hidden() {
    assert_eq!(rotate(&[], 3), Vec::<i32>::new());
    assert_eq!(rotate(&[1, 2], 2), vec![1, 2]);
    assert_eq!(rotate(&[1, 2, 3], 1), vec![2, 3, 1]);
}

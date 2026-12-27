#[test]
fn visible() {
    assert_eq!(chunk_sums(&[1, 2, 3], 2), vec![3, 3]);
}

#[test]
fn hidden() {
    assert_eq!(chunk_sums(&[1, 2], 2), vec![3]);
    assert_eq!(chunk_sums(&[], 2), Vec::<i32>::new());
    assert_eq!(chunk_sums(&[1, 1, 1, 1, 1], 4), vec![4, 1]);
}

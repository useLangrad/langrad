#[test]
fn visible() {
    assert_eq!(sort_desc(vec![1, 3, 2]), vec![3, 2, 1]);
}

#[test]
fn hidden() {
    assert_eq!(sort_desc(vec![]), Vec::<i32>::new());
    assert_eq!(sort_desc(vec![-1, 0, -1]), vec![0, -1, -1]);
}

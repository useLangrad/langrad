#[test]
fn visible() {
    assert_eq!(index_of(&["a", "b"], "a"), Some(0));
}

#[test]
fn hidden() {
    assert_eq!(index_of(&["a", "b", "b"], "b"), Some(1));
    assert_eq!(index_of(&[], "x"), None);
    assert_eq!(index_of(&["a"], "x"), None);
}

#[test]
fn visible() {
    assert_eq!(count_words("a  b"), 2);
}

#[test]
fn hidden() {
    assert_eq!(count_words(""), 0);
    assert_eq!(count_words(" x "), 1);
    assert_eq!(count_words("a\tb\nc"), 3);
}

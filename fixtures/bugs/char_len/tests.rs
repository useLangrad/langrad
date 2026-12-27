#[test]
fn visible() {
    assert_eq!(shorten("hi", 5), "hi");
}

#[test]
fn hidden() {
    assert_eq!(shorten("héllo", 2), "hé");
    assert_eq!(shorten("abc", 0), "");
    assert_eq!(shorten("日本語", 1), "日");
}

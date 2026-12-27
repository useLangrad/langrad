#[test]
fn visible() {
    assert_eq!(palindrome("Level"), true);
}

#[test]
fn hidden() {
    assert_eq!(palindrome("A man, a plan, a canal: Panama"), true);
    assert_eq!(palindrome("ab"), false);
    assert_eq!(palindrome(""), true);
}

#[test]
fn visible() {
    assert_eq!(balanced(")("), false);
}

#[test]
fn hidden() {
    assert_eq!(balanced("(a(b))"), true);
    assert_eq!(balanced("("), false);
    assert_eq!(balanced(""), true);
    assert_eq!(balanced("())("), false);
}

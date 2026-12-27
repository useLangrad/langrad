#[test]
fn visible() {
    assert_eq!(parse_pair("a=b=c"), Some(("a", "b=c")));
}

#[test]
fn hidden() {
    assert_eq!(parse_pair("a="), Some(("a", "")));
    assert_eq!(parse_pair("=b"), None);
    assert_eq!(parse_pair("ab"), None);
}

#[test]
fn visible() {
    assert_eq!(parse_port("70000"), None);
}

#[test]
fn hidden() {
    assert_eq!(parse_port("80"), Some(80));
    assert_eq!(parse_port("0"), None);
    assert_eq!(parse_port(" 443 "), Some(443));
    assert_eq!(parse_port("x"), None);
    assert_eq!(parse_port("65535"), Some(65535));
}

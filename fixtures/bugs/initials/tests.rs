#[test]
fn visible() {
    assert_eq!(initials("ada lovelace"), "AL");
}

#[test]
fn hidden() {
    assert_eq!(initials(""), "");
    assert_eq!(initials("x"), "X");
    assert_eq!(initials("grace b hopper"), "GBH");
}

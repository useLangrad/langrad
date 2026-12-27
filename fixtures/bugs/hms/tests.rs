#[test]
fn visible() {
    assert_eq!(hms(3661), "1:01:01");
}

#[test]
fn hidden() {
    assert_eq!(hms(0), "0:00:00");
    assert_eq!(hms(59), "0:00:59");
    assert_eq!(hms(7325), "2:02:05");
}

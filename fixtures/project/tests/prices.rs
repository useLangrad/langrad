use shop::price::{discounted, parse_cents};

#[test]
fn reads_prices() {
    assert_eq!(parse_cents("12.5"), Some(1250));
    assert_eq!(parse_cents("7"), Some(700));
    assert_eq!(parse_cents("1.234"), None);
}

#[test]
fn takes_percent_off() {
    assert_eq!(discounted(999, 10), 900);
}

use office::{
    date,
    decimal::Decimal,
    money::{self, Marks},
};

fn d(s: &str) -> Decimal {
    Decimal::parse(s).unwrap()
}

#[test]
fn decimals_are_exact() {
    assert_eq!(d("0.1").plus(d("0.2")).unwrap(), d("0.3"));
    assert_eq!(d("1.10").times(d("3")).unwrap().to_string(), "3.3");
    assert_eq!(d("5").fixed(2), "5.00");
    assert_eq!(d("-0.05").to_string(), "-0.05");
    assert_eq!(d("100.00"), d("100"));
    assert_eq!(d("100").digits(), 1);
    assert!(d("-1.5") < d("-1.49") && d("2") > d("1.999"));
    assert_eq!(d("10").minus(d("0.01")).unwrap(), d("9.99"));
}

#[test]
fn halves_are_rounded_away_from_zero() {
    for (a, b) in [
        ("0.125", "0.13"),
        ("-0.125", "-0.13"),
        ("0.1249", "0.12"),
        ("2", "2"),
        ("0.995", "1"),
    ] {
        assert_eq!(d(a).round(2).unwrap(), d(b), "{a}");
    }
    assert_eq!(d("1").over(d("3"), 4).unwrap(), d("0.3333"));
    assert_eq!(d("-2").over(d("3"), 4).unwrap(), d("-0.6667"));
    assert_eq!(d("1.2345678").over(d("10"), 2).unwrap(), d("0.12"));
}

#[test]
fn too_large_numbers_are_refused_and_never_wrong() {
    let big = d("99999999999999999999999999999999999999");
    assert!(big.plus(big).is_err());
    assert!(big.times(big).is_err());
    assert!(big.over(d("0.001"), 2).is_err());
    assert!(d("1").over(Decimal::ZERO, 2).is_err());
    assert!(big > d("0.0000000000000000000000000001"));
    for bad in [
        "",
        "-",
        ".",
        "1.",
        ".5",
        "1e5",
        "+1",
        "1,0",
        "NaN",
        "--1",
        &"9".repeat(61),
    ] {
        assert!(Decimal::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn amounts_in_many_styles() {
    for (s, value, currency) in [
        ("$1,234.50", "1234.50", Some("$")),
        ("1.234,50 €", "1234.50", Some("EUR")),
        ("৳১,২০,০০০", "120000", None),
        ("CHF 1'234.50", "1234.5", Some("CHF")),
        ("1 234,50", "1234.5", None),
        ("(12.00) USD", "-12", Some("USD")),
        ("-£5.10", "-5.1", Some("GBP")),
        ("£-5.10", "-5.1", Some("GBP")),
        ("0.125", "0.125", None),
        ("1234.567", "1234.567", None),
        ("US$5 USD", "5", Some("USD")),
    ] {
        let a = money::read(s, None, false).unwrap_or_else(|e| panic!("{s}: {e}"));
        assert_eq!(a.value, d(value), "{s}");
        if !s.starts_with('৳') {
            assert_eq!(a.currency.as_deref(), currency, "{s}");
        } else {
            assert_eq!(a.currency.as_deref(), Some("BDT"));
        }
    }
}

#[test]
fn unclear_amounts_are_not_guessed() {
    for bad in [
        "",
        "1O0.00",
        "1,23.4",
        "12.34.56",
        "1,2,3",
        "10.",
        "5 EUR USD",
        "$5 €",
        "--5",
        "1..2",
        "12 5",
        "?",
        "1,2345.00",
    ] {
        assert!(money::read(bad, None, false).is_err(), "{bad}");
    }
    assert!(money::read("1,234", None, false).is_err());
    let read = |s, m, few| money::read(s, m, few).map(|a| a.value);
    assert_eq!(read("1,234", Some(Marks::Point), false), Ok(d("1234")));
    assert_eq!(read("1,234", Some(Marks::Comma), false), Ok(d("1.234")));
    assert_eq!(read("1,234", None, true), Ok(d("1234")));
    assert!(read("12,50", Some(Marks::Point), true).is_err());
}

#[test]
fn a_document_shows_its_decimal_mark() {
    assert_eq!(money::marks("sum 1,234.50 and 3.00"), Some(Marks::Point));
    assert_eq!(money::marks("1.234,50 €"), Some(Marks::Comma));
    assert_eq!(money::marks("3.00 3,00"), None);
    assert_eq!(money::marks("on 12.03.2026, 1,234"), None);
}

#[test]
fn days_and_times() {
    assert_eq!(date::days(1970, 1, 1), Some(0));
    assert_eq!(date::days(2024, 2, 29), Some(19_782));
    assert_eq!(date::days(2023, 2, 29), None);
    for day in (-200_000..200_000).step_by(37) {
        let (y, m, d) = date::civil(day);
        assert_eq!(date::days(y, m, d), Some(day));
    }
    let t = 1_773_307_800;
    assert_eq!(date::shown(t), "2026-03-12 09:30 UTC");
    for s in [
        "2026-03-12T09:30:00Z",
        "2026-03-12 09:30 UTC",
        "2026-03-12T15:30+06:00",
        "2026-03-12T04:30:00.000-05:00",
    ] {
        assert_eq!(date::time(s), Some(t), "{s}");
    }
    assert_eq!(date::time("2026-03-12"), Some(t - 9 * 3600 - 1800));
    for bad in [
        "",
        "12/03/2026",
        "2026-03-12T09:30",
        "2026-13-01",
        "2026-03-12T25:00Z",
        "2026-3-1",
        "2026-03-12T09:30+é:00",
    ] {
        assert_eq!(date::time(bad), None, "{bad}");
    }
}

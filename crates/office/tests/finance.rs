//! Prices and rates here are made-up test data.
use office::{date, decimal::Decimal, finance::*};

fn d(s: &str) -> Decimal {
    Decimal::parse(s).unwrap()
}

const POSITIONS: &str = "name,quantity,price,currency,time,source
Alpha,10,25.50,USD,2026-03-12T08:00:00Z,test exchange
Beta,3,19.99,EUR,2026-03-12T08:00:00Z,test exchange
Gamma,1000,150,JPY,2026-03-12T08:00:00Z,test exchange
EUR,100,,EUR,,
";
const RATES: &str = "from,to,rate,time,source
EUR,USD,1.0850,2026-03-12T09:00:00Z,test bank
USD,JPY,149.25,2026-03-12T09:00:00Z,test bank
EUR,USD,1.0100,2026-03-01T09:00:00Z,test bank
";

fn now() -> i64 {
    date::time("2026-03-12T10:00:00Z").unwrap()
}
fn settings() -> Settings {
    Settings {
        currency: "USD".into(),
        fresh: 86_400,
        scenario: None,
    }
}
fn run(p: &str, r: &str, s: &Settings) -> Report {
    calculate(&positions(p).unwrap(), &rates(r).unwrap(), s, now()).unwrap()
}

#[test]
fn several_currencies_give_the_known_total() {
    let r = run(POSITIONS, RATES, &settings());
    let values: Vec<String> = r.lines.iter().map(|l| l.value.unwrap().fixed(2)).collect();
    // 255; 59.97 x 1.085 = 65.06745; 150000 / 149.25 = 1005.0251...; 108.5
    assert_eq!(values, ["255.00", "65.07", "1005.03", "108.50"]);
    assert_eq!(r.total, d("1433.60"));
    assert_eq!(r.with_stale, r.total);
    assert!(r.complete, "{:?}", r.problems);
    let used = r.lines[2].rate.as_ref().unwrap();
    assert!(used.divided && used.source == "test bank" && used.time == now() - 3600);
    assert!(r.notice.contains("not financial advice"));
    assert_eq!(r, run(POSITIONS, RATES, &settings()));
}

#[test]
fn stale_values_are_shown_but_not_counted() {
    let old = RATES.replace("2026-03-12T09:00:00Z", "2026-03-10T09:00:00Z");
    let r = run(POSITIONS, &old, &settings());
    assert_eq!(r.total, d("255"));
    assert_eq!(r.with_stale, d("1433.60"));
    assert_eq!(r.lines[1].state, State::Stale);
    assert!(!r.complete && r.lines[1].why[0].contains("too old, from 2026-03-10"));
    // Exactly at the limit it is still good, one second later not.
    let mut s = settings();
    s.fresh = 7200;
    assert!(run(POSITIONS, RATES, &s).complete);
    s.fresh = 7199;
    assert!(!run(POSITIONS, RATES, &s).complete);
    // A price without a time may be any age.
    let r = run(
        "name,quantity,price,currency\nA,1,5,USD\n",
        RATES,
        &settings(),
    );
    assert_eq!((r.lines[0].state, r.total), (State::Stale, Decimal::ZERO));
}

#[test]
fn missing_values_are_shown() {
    let p = "name,quantity,price,currency,time\nA,,5,USD,2026-03-12\nB,1,,USD,2026-03-12\nC,1,5,,2026-03-12\nD,1,5,GBP,2026-03-12\nE,1x,5,USD,2026-03-12\nF,1,5,USD,2027-01-01\nG,1,1,USD,2026-03-12\n";
    let r = run(p, RATES, &settings());
    assert_eq!(r.total, d("1"));
    assert!(
        r.lines[..6]
            .iter()
            .all(|l| l.state == State::Missing && l.value.is_none())
    );
    let all = r.problems.join("\n");
    for w in [
        "A (line 2): the quantity is missing",
        "the price is missing",
        "the currency is missing",
        "no rate between GBP and USD",
        "line 6: the quantity is unclear",
        "from the future",
    ] {
        assert!(all.contains(w), "{w} not in {all}");
    }
}

#[test]
fn doubtful_rates_are_not_used() {
    let bad = "from,to,rate,time,source\nEUR,USD,1.1,2026-03-12,\nEUR,USD,1.1,,bank\nEUR,USD,0,2026-03-12,bank\nEUR,USD,-1,2026-03-12,bank\nEUR,XXX,1,2026-03-12,bank\nEUR,EUR,1,2026-03-12,bank\nEUR,USD,\"1,085\",2026-03-12,bank\n";
    let r = rates(bad).unwrap();
    assert_eq!((r.rows.len(), r.problems.len()), (0, 7), "{:?}", r.problems);
    let two = format!("{RATES}EUR,USD,1.09,2026-03-12T09:00:00Z,other bank\n");
    let r = run(POSITIONS, &two, &settings());
    assert!(r.lines[1].why[0].contains("two different rates") && r.lines[1].value.is_none());
    let future = "from,to,rate,time,source\nEUR,USD,1.1,2026-03-13,bank\n";
    assert!(run(POSITIONS, future, &settings()).lines[1].why[0].contains("future"));
}

#[test]
fn scenarios_can_be_repeated() {
    let mut s = settings();
    s.scenario = Some(Scenario {
        name: "bad day".into(),
        changes: vec![
            Change {
                target: Target::EveryPrice,
                percent: d("-10"),
            },
            Change {
                target: Target::Price("Alpha".into()),
                percent: d("-50"),
            },
            Change {
                target: Target::Currency("EUR".into()),
                percent: d("20"),
            },
            Change {
                target: Target::Currency("JPY".into()),
                percent: d("-100"),
            },
        ],
    });
    let r = run(POSITIONS, RATES, &s);
    // 255 x 0.9 x 0.5; 59.97 x 0.9 x 1.302 = 70.272846; nothing; 100 x 1.302
    let values: Vec<String> = r.lines.iter().map(|l| l.value.unwrap().fixed(2)).collect();
    assert_eq!(values, ["114.75", "70.27", "0.00", "130.20"]);
    assert!(
        r.assumptions
            .iter()
            .any(|a| a.contains("bad day") && a.contains("not a forecast"))
    );
    assert_eq!(r.id, run(POSITIONS, RATES, &s).id);
    assert_ne!(r.id, run(POSITIONS, RATES, &settings()).id);
    let text = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);

    let go = |changes| {
        let mut s = settings();
        s.scenario = Some(Scenario {
            name: "x".into(),
            changes,
        });
        calculate(
            &positions(POSITIONS).unwrap(),
            &rates(RATES).unwrap(),
            &s,
            now(),
        )
    };
    let c = |t: Target, p: &str| Change {
        target: t,
        percent: d(p),
    };
    assert!(go(vec![]).is_err());
    assert!(go(vec![c(Target::Price("Nobody".into()), "1")]).is_err());
    assert!(go(vec![c(Target::Currency("USD".into()), "1")]).is_err());
    assert!(go(vec![c(Target::EveryPrice, "-101")]).is_err());
    assert!(go(vec![c(Target::EveryPrice, "1"), c(Target::EveryPrice, "1")]).is_err());
}

#[test]
fn bad_files_are_refused() {
    let e = |s: &str| positions(s).unwrap_err().to_string();
    assert!(e("name,price,currency\nA,1,USD").contains("a column named quantity"));
    assert!(e("name,quantity,qty,price,currency\n").contains("two columns"));
    assert!(e(&"a".repeat(5_000_001)).contains("too large"));
    assert!(rates("from,to,rate,time\n").is_err());
    let mut s = settings();
    s.currency = "ABC".into();
    assert!(
        calculate(
            &positions(POSITIONS).unwrap(),
            &rates(RATES).unwrap(),
            &s,
            0
        )
        .is_err()
    );
    let huge = format!(
        "name,quantity,price,currency\nA,{0},{0},USD\n",
        "9".repeat(30)
    );
    assert!(
        calculate(
            &positions(&huge).unwrap(),
            &rates(RATES).unwrap(),
            &settings(),
            0
        )
        .is_err()
    );
    let none = run("name,quantity,price,currency\n", RATES, &settings());
    assert!(!none.complete);
}

#[test]
fn the_export_shows_everything_and_runs_nothing() {
    let p = POSITIONS
        .replace("Alpha", "\"=cmd|' /C calc'!A0\"")
        .replace("Gamma,1000", "Gamma,");
    let r = run(&p, RATES, &settings());
    let csv = r.csv().unwrap();
    assert!(csv.contains("'=cmd") && !csv.contains("\n=cmd"));
    for w in [
        "not financial advice",
        "test bank",
        "2026-03-12 09:00 UTC",
        "missing, not in the total",
        "incomplete",
    ] {
        assert!(csv.contains(w), "{w} not in {csv}");
    }
    let sheets = r.sheets().unwrap();
    assert!(format!("{sheets:?}").contains("ROUND(B6*C6*G6,2)"));
    office::sheet::xlsx(&sheets).unwrap();
    // Numbers too long for a spreadsheet are kept as text, not changed.
    let long = "name,quantity,price,currency,time\nA,1.23456789012345678,1,USD,2026-03-12\n";
    let s = run(long, RATES, &settings()).sheets().unwrap();
    assert!(format!("{s:?}").contains("Text(\"1.23456789012345678\")"));
    office::sheet::xlsx(&s).unwrap();
}

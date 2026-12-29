use office::{decimal::Decimal, sheet::*};
use std::io::{Cursor, Read};

fn d(s: &str) -> Decimal {
    Decimal::parse(s).unwrap()
}
fn part(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}
fn one(cells: Vec<Cell>) -> Sheet {
    Sheet {
        name: "Test".into(),
        rows: vec![cells],
    }
}
const FIRST: &str = "xl/worksheets/sheet1.xml";

#[test]
fn a_workbook_with_all_kinds_of_cells() {
    let sheets = [
        Sheet {
            name: "Sums & more".into(),
            rows: vec![
                vec![Cell::Heading("Item".into()), Cell::Heading("Price".into())],
                vec![Cell::text("Tea <\"green\">"), Cell::Money(d("2.5"))],
                vec![Cell::text("茶"), Cell::Number(d("-3"))],
                vec![Cell::Empty, Cell::formula("SUM(B2:B3)", d("-0.5")).unwrap()],
                vec![Cell::Day(20_524), Cell::Yes(true)],
            ],
        },
        Sheet {
            name: "Empty".into(),
            rows: vec![],
        },
    ];
    let bytes = xlsx(&sheets).unwrap();
    assert_eq!(bytes, xlsx(&sheets).unwrap());
    let names: Vec<String> = zip::ZipArchive::new(Cursor::new(&bytes))
        .unwrap()
        .file_names()
        .map(|n| n.unwrap().into_owned())
        .collect();
    assert_eq!(names.len(), 7);
    let x = part(&bytes, FIRST);
    for want in [
        r#"<c r="B2" s="3"><v>2.5</v></c>"#,
        r#"<c r="B3" s="0"><v>-3</v></c>"#,
        r#"<c r="B4" s="3"><f>SUM(B2:B3)</f><v>-0.5</v></c>"#,
        r#"<c r="A5" s="4"><v>46093</v></c>"#,
        r#"<c r="B5" t="b"><v>1</v></c>"#,
        "Tea &lt;&quot;green&quot;&gt;",
        "茶",
    ] {
        assert!(x.contains(want), "{want} not in {x}");
    }
    assert!(part(&bytes, "xl/workbook.xml").contains(r#"name="Sums &amp; more" sheetId="1""#));
    // For looking at the file with other programs
    if let Ok(path) = std::env::var("OFFICE_TEST_XLSX") {
        std::fs::write(path, bytes).unwrap();
    }
}

#[test]
fn text_never_becomes_a_formula() {
    for bad in [
        "=1+1",
        "+1",
        "-1",
        "@SUM(A1)",
        " =1",
        "\t=1",
        "=HYPERLINK(\"http://evil.example.com\")",
        "＝1",
    ] {
        let s = one(vec![Cell::text(bad)]);
        let x = part(&xlsx(std::slice::from_ref(&s)).unwrap(), FIRST);
        assert!(
            !x.contains("<f>") && x.contains(r#"s="1" t="inlineStr""#),
            "{x}"
        );
        let c = csv(&s).unwrap();
        assert!(c.trim_start_matches('"').starts_with('\''), "{c}");
    }
    assert_eq!(
        csv(&one(vec![Cell::text("a,\"b\""), Cell::Money(d("-5"))])).unwrap(),
        "\"a,\"\"b\"\"\",-5.00\n"
    );
}

#[test]
fn text_cannot_break_out_of_the_file() {
    let x = part(
        &xlsx(&[one(vec![Cell::text(
            "</t></is></c><c><f>1</f></c>\u{1}\u{fffe}_x0041_\r]]>",
        )])])
        .unwrap(),
        FIRST,
    );
    assert!(!x.contains("<f>") && !x.contains('\u{1}') && !x.contains('\u{fffe}'));
    assert!(
        x.contains("_x0001__xFFFE__x005F_x0041__x000D_]]&gt;"),
        "{x}"
    );
}

#[test]
fn only_plain_arithmetic_is_a_formula() {
    for good in [
        "SUM(A1:A9)",
        "ROUND(B2*C2/1.5,2)",
        "$A$1+(B2-3)",
        "MAX(A1,B1)",
    ] {
        assert!(Formula::new(good).is_ok(), "{good}");
    }
    for bad in [
        "",
        "=A1",
        "HYPERLINK(\"x\")",
        "WEBSERVICE(A1)",
        "cmd|'/c calc'!A0",
        "Sheet2!A1",
        "[1]A1",
        "SUM(A1",
        "A1)",
        "A1)(",
        "INDIRECT(A1)",
        "A1&B1",
        "\"a\"",
        "A0",
        "SUM (A1)",
        "A1\nB1",
    ] {
        assert!(Formula::new(bad).is_err(), "{bad}");
    }
}

#[test]
fn what_a_spreadsheet_cannot_hold_is_refused() {
    let number = d("1234567890.123456");
    assert!(
        xlsx(&[one(vec![Cell::Number(number)])])
            .unwrap_err()
            .to_string()
            .contains("15 digits")
    );
    assert!(xlsx(&[one(vec![Cell::text("a".repeat(32_768))])]).is_err());
    assert!(xlsx(&[one(vec![Cell::Day(-40_000)])]).is_err());
    assert!(xlsx(&[]).is_err());
    for name in ["", "a/b", "a:b", "[a]", "'a", &"a".repeat(32)] {
        assert!(
            xlsx(&[Sheet {
                name: name.into(),
                rows: vec![]
            }])
            .is_err(),
            "{name}"
        );
    }
    let named = |n: &str| Sheet {
        name: n.into(),
        rows: vec![],
    };
    assert!(xlsx(&[named("A"), named("a")]).is_err());
    assert!(xlsx(&[one(vec![Cell::Empty; 16_385])]).is_err());
}

#[test]
fn column_names() {
    for (n, s) in [
        (0, "A"),
        (25, "Z"),
        (26, "AA"),
        (701, "ZZ"),
        (702, "AAA"),
        (16_383, "XFD"),
    ] {
        assert_eq!(column(n), s);
    }
}

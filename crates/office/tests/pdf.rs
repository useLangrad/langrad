mod common;
use common::{Dice, pages, pdf as build, stream, zipped};
use office::{decimal::Decimal, invoice, pdf::read};
use std::time::{Duration, Instant};

const INVOICE: &str = "BT /F1 10 Tf 50 700 Td (Invoice No: T-7) Tj ET
BT /F1 10 Tf 1 0 0 1 50 650 Tm (Item) Tj 200 0 Td (Qty) Tj 80 0 Td (Price) Tj 80 0 Td (Amount) Tj ET
BT /F1 10 Tf 1 0 0 1 50 630 Tm [(Bl) 20 (ue) -278 (pen)] TJ 200 0 Td (10) Tj 80 0 Td (1.50) Tj 80 0 Td (15.00) Tj ET
BT /F1 10 Tf 1 0 0 1 50 610 Tm (Total) Tj 360 0 Td (USD 15.00) Tj ET";

#[test]
fn pages_keep_their_numbers_and_tables_their_columns() {
    let p = read(&pages(&[
        "BT /F1 12 Tf 14 TL 50 700 Td (First \\(1\\) caf\\351) Tj T* (next line) Tj ET",
        "",
        INVOICE,
    ]))
    .unwrap();
    assert_eq!(p.iter().map(|p| p.number).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(p[0].text, "First (1) café\nnext line");
    assert_eq!(p[0].note, None);
    assert!(p[1].text.is_empty() && p[1].note.is_some());
    assert!(
        p[2].text.contains("Blue pen  10  1.50  15.00"),
        "{}",
        p[2].text
    );
    let i = invoice::from_text(&p[2].text).unwrap();
    assert!(i.adds_up, "{:?}", i.issues);
    assert_eq!(i.total.get(), Some(Decimal::whole(15)));
}

#[test]
fn letters_from_the_table_of_the_font() {
    let map = "1 begincodespacerange <0000> <FFFF> endcodespacerange
2 beginbfchar <0001> <09AC> <0002> <09BE> endbfchar
2 beginbfrange <0010> <0012> <0041> <0020> <0021> [<0066006C> <0021>] endbfrange";
    let all = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Contents 6 0 R /Resources << /Font << /F1 4 0 R >> >> >>".to_vec(),
        b"<< /Type /Font /Subtype /Type0 /Encoding /Identity-H /ToUnicode 5 0 R /DescendantFonts [<< /DW 500 /W [1 [600 0]] >>] >>".to_vec(),
        stream("/Filter /FlateDecode", &zipped(map.as_bytes())),
        stream("", b"BT /F1 12 Tf 10 10 Td <00010002001000110012002000210099> Tj ET"),
    ];
    let p = read(&build(&all)).unwrap();
    assert_eq!(p[0].text, "বাABCfl!\u{fffd}");
    assert!(p[0].note.as_ref().unwrap().starts_with("1 characters"));
}

#[test]
fn objects_inside_a_packed_stream() {
    let inner = "1 0 2 34 << /Type /Catalog /Pages 2 0 R >> << /Type /Pages /Kids [3 0 R] >>";
    let first = inner.find("<<").unwrap();
    let mut data = b"%PDF-1.5\n".to_vec();
    let mut add = |n: usize, o: Vec<u8>| {
        data.extend(format!("{n} 0 obj\n").bytes());
        data.extend(o);
        data.extend(b"\nendobj\n");
    };
    add(
        9,
        stream(
            &format!("/Type /ObjStm /N 2 /First {first} /Filter /FlateDecode"),
            &zipped(inner.as_bytes()),
        ),
    );
    add(
        3,
        b"<< /Type /Page /Contents 5 0 R /Resources << /Font << /F1 << /Subtype /Type1 >> >> >> >>"
            .to_vec(),
    );
    add(5, stream("", b"BT /F1 9 Tf (packed) Tj ET"));
    add(6, stream("/Type /XRef /Root 1 0 R", b"x"));
    assert_eq!(read(&data).unwrap()[0].text, "packed");
}

#[test]
fn what_cannot_be_read_says_why() {
    let e = |d: &[u8]| read(d).unwrap_err().to_string();
    assert!(e(b"hello").contains("not a PDF"));
    assert!(e(b"").contains("not a PDF"));
    assert!(e(b"%PDF-1.4\n").contains("not a complete"));
    let mut locked = pages(&["BT (x) Tj ET"]);
    locked.extend(b"trailer << /Encrypt 9 0 R /Root 1 0 R >>");
    assert!(e(&locked).contains("protected"));
    let lzw = String::from_utf8_lossy(&pages(&[""])).replace("FlateDecode", "LZWDecode");
    let p = read(lzw.as_bytes()).unwrap();
    assert!(p[0].note.as_ref().unwrap().contains("not supported yet"));
    let scan = build(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Kids [3 0 R] >>".to_vec(),
        b"<< /Contents 4 0 R /Resources << /XObject << /I 5 0 R >> >> >>".to_vec(),
        stream("", b"q 100 0 0 100 0 0 cm /I Do Q"),
        stream("/Subtype /Image", b"raw"),
    ]);
    assert!(
        read(&scan).unwrap()[0]
            .note
            .as_ref()
            .unwrap()
            .contains("picture")
    );
}

#[test]
fn a_zip_bomb_is_refused() {
    let bomb = zipped(&vec![b' '; 40_000_000]);
    assert!(bomb.len() < 100_000);
    let file = build(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Kids [3 0 R] >>".to_vec(),
        b"<< /Contents 4 0 R >>".to_vec(),
        stream("/Filter /FlateDecode", &bomb),
    ]);
    let p = read(&file).unwrap();
    assert!(
        p[0].note
            .as_ref()
            .unwrap()
            .contains("far more than its size")
    );
    // Many times the same part, which is small enough alone
    let part = zipped(&vec![b' '; 20_000_000]);
    let file = build(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Kids [3 0 R] >>".to_vec(),
        format!("<< /Contents [{}] >>", "4 0 R ".repeat(1_000)).into(),
        stream("/Filter /FlateDecode", &part),
    ]);
    let start = Instant::now();
    assert!(read(&file).is_err());
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn loops_and_deep_nesting_end() {
    let file = build(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Kids [2 0 R 3 0 R 2 0 R] /Parent 2 0 R >>".to_vec(),
        b"<< /Contents 4 0 R /Resources 5 0 R >>".to_vec(),
        stream(
            "/Subtype /Form",
            b"BT /F1 9 Tf (a) Tj ET /X Do /X Do /X Do /X Do",
        ),
        b"<< /Font << /F1 << /Subtype /Type1 >> >> /XObject << /X 4 0 R >> >>".to_vec(),
    ]);
    assert_eq!(read(&file).unwrap().len(), 1);
    let deep = build(&[[vec![b'['; 100_000], vec![b']'; 100_000]].concat()]);
    assert!(read(&deep).unwrap_err().to_string().contains("too deeply"));
}

#[test]
fn damaged_files_never_crash() {
    let good = pages(&[
        INVOICE,
        "BT /F1 9 Tf (a) Tj ET BI /W 1 ID xx EI BT (b) ' ET",
    ]);
    let mut dice = Dice(99);
    for _ in 0..3_000 {
        let mut bad = good.clone();
        for _ in 0..=dice.below(8) {
            let (i, len) = (dice.below(bad.len()), bad.len());
            match dice.below(4) {
                0 => bad[i] = dice.below(256) as u8,
                1 => bad.truncate(i.max(20)),
                2 => bad[i] = b"0123456789<>[]()/ R"[dice.below(19)],
                _ => {
                    let from = dice.below(len);
                    let piece = bad[from..(from + 30).min(len)].to_vec();
                    bad.splice(i..i, piece);
                }
            }
        }
        let _ = read(&bad);
    }
}

/// Reads a file made by another program, if there is one:
/// OFFICE_TEST_PDF=/path/to/file.pdf
#[test]
fn a_file_from_another_program() {
    if let Ok(path) = std::env::var("OFFICE_TEST_PDF") {
        for p in read(&std::fs::read(path).unwrap()).unwrap() {
            println!("--- {} {:?}\n{}", p.number, p.note, p.text);
        }
    }
}

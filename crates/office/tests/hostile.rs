//! Random mixtures of difficult text must never crash anything.
mod common;
use common::Dice;
use office::{finance, invoice, money, research, sheet, write};

const BITS: [&str; 48] = [
    "।",
    "\"",
    "“",
    "”",
    ".",
    "...",
    "…",
    "[1]",
    "[১]",
    "[",
    "]",
    "[99999999999999999999999]",
    "<",
    ">",
    "</",
    "<script>",
    "<div hidden>",
    "<!--",
    "&#x110000;",
    "&#0;",
    "&amp;",
    "১২",
    "মার্চ",
    "৳",
    "টাকা",
    "\u{9cd}",
    "\u{200d}",
    "\u{202e}",
    "$",
    "€",
    "1,234.50",
    "12/13/14",
    "00:99",
    "31 February",
    "99999999999999999999999999999999999999999",
    "Total",
    "Description  Qty  Amount",
    "VAT 20%",
    "\n",
    "\n\n",
    "\t",
    "  ",
    "|",
    ";",
    ",",
    "é",
    "𝟙𝟚",
    "İ",
];

#[test]
fn nothing_crashes() {
    let mut dice = Dice(5);
    for _ in 0..1_000 {
        let text: String = (0..dice.below(40))
            .map(|_| {
                let space = [" ", ""][dice.below(2)];
                format!("{}{space}", BITS[dice.below(BITS.len())])
            })
            .collect();
        let _ = money::read(&text, None, false);
        let _ = money::marks(&text);
        let facts = write::extract(&text, &[]);
        let draft = write::check(&text, &facts, "", write::Language::English);
        assert!(
            draft.lost.is_empty() && draft.changed.is_empty(),
            "{text:?}: {draft:?}"
        );
        for f in [write::Format::Txt, write::Format::Md, write::Format::Html] {
            write::export(&text, f);
        }
        for i in [invoice::from_text(&text), invoice::from_csv(&text)]
            .into_iter()
            .flatten()
        {
            if let Ok(s) = i.sheets() {
                sheet::xlsx(&s).unwrap();
            }
        }
        let _ = finance::positions(&format!("name,quantity,price,currency\n{text}"));
        let _ = finance::rates(&format!("from,to,rate,time,source\n{text}"));
        research::html_text(&text);
        let p = research::Passage {
            number: 1,
            document: "a".into(),
            page: None,
            read: 0,
            text: text.clone(),
        };
        let other = research::Passage {
            number: 2,
            document: "b".into(),
            ..p.clone()
        };
        research::verify(&text, &[&p, &other]);
        research::conflicts(&[&p, &other]);
    }
}

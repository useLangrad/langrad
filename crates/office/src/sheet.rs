//! Real .xlsx files, and .csv files. Text is always stored as text: it cannot
//! become a formula. Formulas come only from the code, through [`Formula`].

use crate::{date, decimal::Decimal};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use std::{
    collections::HashSet,
    io::{Cursor, Write},
    sync::LazyLock,
};

const MOST_ROWS: usize = 1_048_576;
const MOST_COLUMNS: usize = 16_384;
const MOST_CELLS: usize = 2_000_000;
/// Spreadsheet programs keep only this many digits of a number.
pub const MOST_DIGITS: usize = 15;

/// Arithmetic over cells of the same sheet. Nothing that could load, run or
/// send anything gets through.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula(String);

impl Formula {
    pub fn new(text: &str) -> Result<Self> {
        static PART: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"^(?:(?:SUM|ROUND|AVERAGE|MIN|MAX|COUNT|ABS)\(|\$?[A-Z]{1,3}\$?[1-9][0-9]{0,6}\b|[0-9]+(?:\.[0-9]+)?|[-+*/(),:])",
            )
            .unwrap()
        });
        ensure!(
            !text.is_empty() && text.len() <= 1000,
            "a formula needs 1 to 1000 characters"
        );
        let (mut rest, mut open) = (text, 0);
        while !rest.is_empty() {
            let part = PART
                .find(rest)
                .with_context(|| {
                    format!(
                        "this formula is not allowed, only sums and plain arithmetic are: {text}"
                    )
                })?
                .as_str();
            open += i32::from(part.ends_with('(')) - i32::from(part == ")");
            ensure!(open >= 0, "the brackets in {text} do not match");
            rest = &rest[part.len()..];
        }
        ensure!(open == 0, "the brackets in {text} do not match");
        Ok(Self(text.into()))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    Heading(String),
    Number(Decimal),
    /// A number shown with two decimals
    Money(Decimal),
    /// Days since 1970
    Day(i64),
    Yes(bool),
    /// With its result, which is shown until the file is calculated again
    Formula(Formula, Decimal),
}

impl Cell {
    pub fn text(s: impl Into<String>) -> Self {
        Self::Text(s.into())
    }

    /// A formula, already with its result
    pub fn formula(text: &str, result: Decimal) -> Result<Self> {
        Ok(Self::Formula(Formula::new(text)?, result))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<Cell>>,
}

/// `A` for 0, `AB` for 27
pub fn column(mut n: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (n % 26) as u8);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    out.iter().rev().map(|b| *b as char).collect()
}

fn xml(s: &str) -> String {
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new("_(x[0-9A-Fa-f]{4}_)").unwrap());
    // Characters XML cannot hold are written as _x0001_, so text that already
    // looks like that has its own underscore written the same way.
    let s = CODE.replace_all(s, "_x005F_$1");
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\n' | '\t' => out.push(c),
            c if c < ' ' || c == '\u{fffe}' || c == '\u{ffff}' => {
                out.push_str(&format!("_x{:04X}_", c as u32));
            }
            c => out.push_str(&crate::text::escape(c.encode_utf8(&mut [0; 4]))),
        }
    }
    out
}

/// Whether a program that opens the text elsewhere may take it for a formula
fn risky(s: &str) -> bool {
    s.trim_start()
        .starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠', '|', '%'])
        || s.starts_with(['\t', '\r', '\n'])
}

fn number(d: Decimal) -> Result<String> {
    ensure!(
        d.digits() <= MOST_DIGITS,
        "{d} has more than {MOST_DIGITS} digits, a spreadsheet would change it. Store it as text"
    );
    Ok(d.to_string())
}

// Positions in cellXfs below
const PLAIN: u8 = 0;
const MARKED: u8 = 1;
const HEADING: u8 = 2;
const MONEY: u8 = 3;
const DAY: u8 = 4;

const STYLES: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
    r#"<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts>"#,
    r#"<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>"#,
    r#"<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>"#,
    r#"<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>"#,
    r#"<cellXfs count="5">"#,
    r#"<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>"#,
    r#"<xf numFmtId="49" fontId="0" fillId="0" borderId="0" xfId="0" quotePrefix="1" applyNumberFormat="1"/>"#,
    r#"<xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" quotePrefix="1" applyFont="1"/>"#,
    r#"<xf numFmtId="4" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>"#,
    r#"<xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>"#,
    r#"</cellXfs></styleSheet>"#
);

fn cell(place: &str, c: &Cell) -> Result<String> {
    let text = |s: &str, style: u8| -> Result<String> {
        // Counted as the programs do, in UTF-16
        ensure!(
            s.encode_utf16().count() <= 32_767,
            "the text for cell {place} is too long, at most 32767 characters fit"
        );
        Ok(format!(
            r#"<c r="{place}" s="{style}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#,
            xml(s)
        ))
    };
    let value = |v: String, style: u8| format!(r#"<c r="{place}" s="{style}"><v>{v}</v></c>"#);
    Ok(match c {
        Cell::Empty => String::new(),
        Cell::Text(s) => text(s, if risky(s) { MARKED } else { PLAIN })?,
        Cell::Heading(s) => text(s, HEADING)?,
        Cell::Number(d) => value(number(*d)?, PLAIN),
        Cell::Money(d) => value(number(*d)?, MONEY),
        Cell::Day(d) => {
            // Before March 1900 spreadsheets count a day that did not exist.
            let serial = d + 25_569;
            ensure!(
                (61..=2_958_465).contains(&serial),
                "a spreadsheet cannot hold this date"
            );
            value(serial.to_string(), DAY)
        }
        Cell::Yes(b) => format!(r#"<c r="{place}" t="b"><v>{}</v></c>"#, u8::from(*b)),
        Cell::Formula(f, v) => format!(
            r#"<c r="{place}" s="{MONEY}"><f>{}</f><v>{}</v></c>"#,
            xml(&f.0),
            number(*v)?
        ),
    })
}

fn check(sheets: &[Sheet]) -> Result<()> {
    ensure!(
        !sheets.is_empty() && sheets.len() <= 100,
        "a workbook needs 1 to 100 sheets"
    );
    let mut names = HashSet::new();
    let mut cells = 0;
    for s in sheets {
        let n = &s.name;
        ensure!(
            !n.trim().is_empty()
                && n.encode_utf16().count() <= 31
                && !n.contains(['[', ']', ':', '*', '?', '/', '\\'])
                && !n.chars().any(char::is_control)
                && !n.starts_with('\'')
                && !n.ends_with('\''),
            "a sheet name needs 1 to 31 characters and none of [ ] : * ? / \\"
        );
        ensure!(
            names.insert(n.to_lowercase()),
            "two sheets have the name {n}"
        );
        let widest = s.rows.iter().map(Vec::len).max().unwrap_or(0);
        ensure!(
            s.rows.len() <= MOST_ROWS && widest <= MOST_COLUMNS,
            "the sheet {n} is too large"
        );
        cells += s.rows.iter().map(Vec::len).sum::<usize>();
    }
    ensure!(cells <= MOST_CELLS, "the workbook has too many cells");
    Ok(())
}

/// The bytes of an .xlsx file. The same sheets always give the same bytes.
pub fn xlsx(sheets: &[Sheet]) -> Result<Vec<u8>> {
    const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    const TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    check(sheets)?;
    let (mut types, mut list, mut rels) = (String::new(), String::new(), String::new());
    for (i, s) in sheets.iter().enumerate() {
        let i = i + 1;
        types += &format!(
            r#"<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="{TYPE}.worksheet+xml"/>"#
        );
        list += &format!(
            r#"<sheet name="{}" sheetId="{i}" r:id="rId{i}"/>"#,
            xml(&s.name)
        );
        rels += &format!(
            r#"<Relationship Id="rId{i}" Type="{REL}/worksheet" Target="worksheets/sheet{i}.xml"/>"#
        );
    }
    let styles = sheets.len() + 1;
    let mut files = vec![
        (
            "[Content_Types].xml".to_string(),
            format!(
                r#"{HEAD}<Types xmlns="{PACKAGE}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{TYPE}.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="{TYPE}.styles+xml"/>{types}</Types>"#
            ),
        ),
        (
            "_rels/.rels".to_string(),
            format!(
                r#"{HEAD}<Relationships xmlns="{PACKAGE}/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
            ),
        ),
        (
            "xl/workbook.xml".to_string(),
            format!(
                r#"{HEAD}<workbook xmlns="{MAIN}" xmlns:r="{REL}"><sheets>{list}</sheets><calcPr calcId="0" fullCalcOnLoad="1"/></workbook>"#
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels".to_string(),
            format!(
                r#"{HEAD}<Relationships xmlns="{PACKAGE}/relationships">{rels}<Relationship Id="rId{styles}" Type="{REL}/styles" Target="styles.xml"/></Relationships>"#
            ),
        ),
        ("xl/styles.xml".to_string(), STYLES.to_string()),
    ];
    for (i, s) in sheets.iter().enumerate() {
        let mut data = format!(r#"{HEAD}<worksheet xmlns="{MAIN}"><sheetData>"#);
        for (r, row) in s.rows.iter().enumerate() {
            data += &format!(r#"<row r="{}">"#, r + 1);
            for (c, x) in row.iter().enumerate() {
                data += &cell(&format!("{}{}", column(c), r + 1), x)?;
            }
            data += "</row>";
        }
        data += "</sheetData></worksheet>";
        files.push((format!("xl/worksheets/sheet{}.xml", i + 1), data));
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let how = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    for (name, data) in files {
        zip.start_file(name, how)?;
        zip.write_all(data.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

/// One sheet as .csv. Text that a spreadsheet program would run gets a `'` in
/// front, because this format cannot mark it as text.
pub fn csv(sheet: &Sheet) -> Result<String> {
    let mut out = csv::WriterBuilder::new()
        .flexible(true)
        .from_writer(Vec::new());
    for row in &sheet.rows {
        out.write_record(row.iter().map(|c| match c {
            Cell::Empty => String::new(),
            Cell::Text(s) | Cell::Heading(s) if risky(s) => format!("'{s}"),
            Cell::Text(s) | Cell::Heading(s) => s.clone(),
            Cell::Number(d) => d.to_string(),
            Cell::Money(d) | Cell::Formula(_, d) => d.fixed(2),
            Cell::Day(d) => {
                let (y, m, d) = date::civil(*d);
                format!("{y:04}-{m:02}-{d:02}")
            }
            Cell::Yes(b) => if *b { "yes" } else { "no" }.to_string(),
        }))?;
    }
    Ok(String::from_utf8(out.into_inner()?)?)
}

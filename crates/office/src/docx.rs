//! The text of a Word file (.docx), paragraph by paragraph. It reads text
//! only: nothing is run and nothing is loaded from outside. Everything is
//! limited, so a small file cannot fill the memory.

use crate::text;
use anyhow::{Result, bail, ensure};
use std::io::{Cursor, Read};

/// The largest text part of the file after unpacking, in bytes
const MOST_UNPACKED: u64 = 100_000_000;
const MOST_TEXT: usize = 20_000_000;

fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let n = name.strip_prefix('#')?;
            let code = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

fn unescape(s: &str, out: &mut String) {
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|e| *e <= 10);
        match end.and_then(|e| Some((e, entity(&rest[1..e])?))) {
            Some((e, c)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
}

/// Each paragraph as one line. Cells of a table are paragraphs too.
pub fn read(bytes: &[u8]) -> Result<String> {
    // A Word file with a password is no zip file any more.
    ensure!(
        !bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]),
        "This Word file is protected with a password, or it is an old .doc file. Save a copy as .docx without a password first."
    );
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        bail!("This Word file is damaged and could not be read.")
    };
    let Ok(part) = zip.by_name("word/document.xml") else {
        bail!("This is not a Word file, although its name ends in .docx.")
    };
    ensure!(
        part.size() <= MOST_UNPACKED,
        "This Word file unpacks to far more than its size. It was not read."
    );
    let mut xml = Vec::new();
    let read = part.take(MOST_UNPACKED + 1).read_to_end(&mut xml);
    ensure!(
        read.is_ok() && xml.len() as u64 <= MOST_UNPACKED,
        "This Word file is damaged and could not be read."
    );
    let Ok(xml) = String::from_utf8(xml) else {
        bail!("This Word file is damaged and could not be read.")
    };
    let mut out = String::new();
    // Whether the text between tags is shown text, and not removed text
    let mut shown = false;
    let mut rest = xml.as_str();
    while let Some(i) = rest.find('<') {
        if shown {
            unescape(&rest[..i], &mut out);
            ensure!(
                out.len() <= MOST_TEXT,
                "This Word file has too much text. It was not read."
            );
        }
        rest = &rest[i..];
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        let name = tag
            .split([' ', '/', '\t', '\n'])
            .find(|p| !p.is_empty())
            .unwrap_or("");
        let closing = tag.starts_with('/');
        let whole = tag.ends_with('/');
        match name {
            "w:t" => shown = !closing && !whole,
            "w:p" if closing || whole => out.push('\n'),
            "w:tab" => out.push('\t'),
            "w:br" | "w:cr" => out.push(' '),
            _ => {}
        }
    }
    Ok(text::clean(&out).trim().to_string())
}

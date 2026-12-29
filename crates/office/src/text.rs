//! Small helpers for text that nobody has checked yet.

use unicode_normalization::UnicodeNormalization;

/// One spelling for equal letters, Unix line ends, and none of the characters
/// that are invisible or turn the direction of writing around. The joiners
/// stay, Bengali needs them.
pub fn clean(s: &str) -> String {
    s.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => Some('\n'),
            '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' => None,
            '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}' => None,
            c if c.is_control() && c != '\n' && c != '\t' => None,
            c => Some(c),
        })
        .nfc()
        .collect()
}

pub fn ascii_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '০'..='৯' => (b'0' + (c as u32 - '০' as u32) as u8) as char,
            c => c,
        })
        .collect()
}

/// For comparing: without differences in case, spaces, digits and quote marks
pub fn same(s: &str) -> String {
    let s: String = ascii_digits(&clean(s))
        .chars()
        .filter(|c| !matches!(c, '\u{200c}' | '\u{200d}'))
        .map(|c| match c {
            '‹' => '<',
            '’' | '‘' => '\'',
            '“' | '”' | '„' => '"',
            '–' | '—' | '‑' | '−' => '-',
            c => c,
        })
        .collect();
    s.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Text that cannot contain the marks which separate the turns of a chat
pub fn harmless(s: &str) -> String {
    clean(s).replace('<', "‹")
}

/// Untrusted text for a prompt. Each line is marked, so nothing in the text
/// can end the quotation.
pub fn quoted(s: &str) -> String {
    harmless(s)
        .lines()
        .map(|l| format!("> {l}\n"))
        .collect::<String>()
}

pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || ('\u{980}'..='\u{9ff}').contains(&c)
}

pub fn words(s: &str) -> Vec<String> {
    same(s)
        .split(|c| !is_word(c))
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// For HTML and XML
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Text inside Markdown, without HTML and without pictures, which would be
/// loaded from elsewhere when the file is opened
pub fn markdown(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace("![", "!\\[")
}

/// At most `most` characters
pub fn clip(s: &str, most: usize) -> String {
    match s.char_indices().nth(most) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

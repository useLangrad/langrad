//! Text that came from outside, made fit for a prompt. The ideas are those of
//! `office::text`, which is private to that crate.

/// Unix line ends, none of the characters that are invisible or turn the
/// direction of writing around, and none of the marks that separate the turns
/// of a chat.
pub fn harmless(s: &str) -> String {
    s.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => Some('\n'),
            '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' => None,
            '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}' => None,
            c if c.is_control() && c != '\n' && c != '\t' => None,
            '<' => Some('‹'),
            c => Some(c),
        })
        .collect()
}

/// Each line is marked, so nothing in the text can end the quotation.
pub fn quoted(s: &str) -> String {
    harmless(s)
        .lines()
        .map(|l| format!("> {l}\n"))
        .collect::<String>()
}

/// The beginning of a text, at most `most` bytes, ending between two letters.
pub fn beginning(s: &str, most: usize) -> &str {
    let mut end = most.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A name as one line without control characters, and never long.
pub fn one_line(s: &str) -> String {
    let all: String = s
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    match all.char_indices().nth(200) {
        Some((i, _)) => format!("{}…", &all[..i]),
        None => all,
    }
}

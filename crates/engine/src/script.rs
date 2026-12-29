//! Writing this product does not offer. Models neither read questions in it
//! nor write it.

use anyhow::{Result, ensure};

/// U+0900 to U+09FF, without the two full stops that other scripts share.
fn barred(c: char) -> bool {
    matches!(c, '\u{900}'..='\u{963}' | '\u{966}'..='\u{9ff}')
}

pub fn offered(text: &str) -> bool {
    !text.contains(barred)
}

pub fn check(text: &str) -> Result<()> {
    ensure!(offered(text), "this language is not supported");
    Ok(())
}

/// Whether these bytes begin or hold a character of that block. A model may
/// spread one character over several tokens, so `before` is what is still open.
pub(crate) fn begins(before: &[u8], token: &[u8]) -> bool {
    let mut last = before.last().copied();
    token.iter().any(|b| {
        let hit = last == Some(0xe0) && matches!(b, 0xa4..=0xa7);
        last = Some(*b);
        hit
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_that_block_is_barred() {
        for c in ['\u{905}', '\u{96f}', '\u{985}', '\u{9e6}'] {
            assert!(!offered(&format!("ok {c}")), "{c:?}");
            assert!(check(&c.to_string()).is_err());
        }
        for text in ["", "hello", "日本語", "தமிழ்", "ਪੰਜਾਬੀ।", "العربية", "Ọjọ́"]
        {
            assert!(offered(text), "{text}");
        }
    }

    #[test]
    fn every_way_to_split_a_character_is_noticed() {
        for c in '\u{900}'..='\u{9ff}' {
            let s = c.to_string();
            let b = s.as_bytes();
            assert!(begins(&[], b) && begins(&b[..1], &b[1..]) && begins(&b[..1], &b[1..2]));
        }
        for text in ["தமிழ்", "ਪੰਜਾਬੀ", "hello", "é", "日本", "🚀"] {
            assert!(!begins(&[], text.as_bytes()), "{text}");
        }
        assert!(!begins(&[0xe0], &[0xae, 0xa4]));
        assert!(!begins(&[], &[0xe0]));
    }
}

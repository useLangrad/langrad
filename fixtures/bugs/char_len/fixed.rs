/// Shorten text to at most `max` characters, without splitting a character.
pub fn shorten(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

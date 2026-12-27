/// Number of words separated by any amount of whitespace.
pub fn count_words(s: &str) -> usize {
    s.split_whitespace().count()
}

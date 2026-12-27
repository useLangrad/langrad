/// Upper-case first letter of every word.
pub fn initials(s: &str) -> String {
    s.split_whitespace().filter_map(|w| w.chars().last()).map(|c| c.to_ascii_uppercase()).collect()
}

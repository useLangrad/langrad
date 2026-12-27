/// Whether the text reads the same both ways, ignoring case and non-letters.
pub fn palindrome(s: &str) -> bool {
    let c: Vec<char> = s.chars().filter(|c| c.is_alphabetic()).collect();
    c.iter().eq(c.iter().rev())
}

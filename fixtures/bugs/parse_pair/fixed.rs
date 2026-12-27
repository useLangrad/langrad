/// Parse `key=value`. The value may itself contain `=`.
pub fn parse_pair(s: &str) -> Option<(&str, &str)> {
    let (k, v) = s.split_once('=')?;
    if k.is_empty() {
        return None;
    }
    Some((k, v))
}

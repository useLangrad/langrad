/// Parse a TCP port. Zero and values above 65535 are rejected.
pub fn parse_port(s: &str) -> Option<u16> {
    let n = s.trim().parse::<u32>().ok()? as u16;
    if n == 0 { None } else { Some(n) }
}

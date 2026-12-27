/// Format seconds as H:MM:SS.
pub fn hms(s: u32) -> String {
    format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

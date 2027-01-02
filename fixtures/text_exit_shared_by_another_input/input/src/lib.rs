pub fn label(minutes: u64) -> Option<&'static str> {
    if minutes == 0 {
        return Some("0sec");
    }
    if minutes > 2 { Some("0sec") } else { None }
}

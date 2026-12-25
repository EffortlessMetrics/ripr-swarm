pub fn label(minutes: u64) -> &'static str {
    if minutes == 0 {
        return "0sec";
    }
    if minutes > 2 { "0sec" } else { "0s" }
}

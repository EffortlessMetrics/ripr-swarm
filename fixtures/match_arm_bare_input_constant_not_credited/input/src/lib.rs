pub fn reason(value: Option<u32>) -> u32 {
    match value {
        Some(_) => 1,
        _ => 7,
    }
}

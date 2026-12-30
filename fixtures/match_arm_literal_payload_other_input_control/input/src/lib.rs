pub fn retry_delay(attempt: Option<u8>) -> Option<u8> {
    match attempt {
        Some(0) => Some(5),
        _ => None,
    }
}

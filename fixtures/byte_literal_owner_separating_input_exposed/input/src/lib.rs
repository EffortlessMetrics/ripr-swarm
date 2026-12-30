pub fn digit(b: u8) -> u64 {
    ((b - b'0') % 9) as u64
}

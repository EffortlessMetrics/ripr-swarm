pub fn digit(b: u8) -> u64 {
    ((b - 48) % 9) as u64
}

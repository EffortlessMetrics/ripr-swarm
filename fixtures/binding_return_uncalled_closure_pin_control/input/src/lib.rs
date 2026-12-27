pub fn split(byte: u8) -> (u8, u8) {
    let high = (byte & 0xf0) >> 4;
    let low = byte & 0x07;

    (high, low)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_reads_both_nibbles() {
        let _check = || assert_eq!(split(0x6b), (6, 11));
    }
}

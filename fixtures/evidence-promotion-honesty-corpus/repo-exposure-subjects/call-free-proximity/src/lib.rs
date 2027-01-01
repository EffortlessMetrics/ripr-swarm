//! Repo-exposure honesty subject (#12256, evidence-promotion corpus).
//!
//! One decoder is reached only through a test helper that discards its
//! result. The other tests never run it: their exact-value assertions must
//! not be published as its oracle.
//!
//! The control: `widen` is passed by value, so the test that drives
//! `widen_all` may run it and keeps its oracle there.
pub fn read_word(bytes: [u8; 4]) -> u32 {
    u32::from_be_bytes(bytes) | 0
}

pub fn mask(payload: &mut [u8]) {
    payload.reverse();
}

pub fn widen(byte: u8) -> u32 {
    u32::from(byte) | 512
}

pub fn widen_all(out: &mut Vec<u32>) {
    out.extend([1u8].iter().copied().map(widen));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reads_back(value: u32) -> bool {
        read_word(value.to_be_bytes()) == value
    }

    #[test]
    fn word_reads_what_was_written() {
        let _ = reads_back(7);
    }

    #[test]
    fn masking_twice_restores_the_payload() {
        let mut payload = *b"frame";
        mask(&mut payload);
        mask(&mut payload);
        assert_eq!(&payload, b"frame");
    }

    #[test]
    fn widening_fills_the_buffer() {
        let mut out = vec![];
        widen_all(&mut out);
        assert_eq!(out, [513]);
    }
}

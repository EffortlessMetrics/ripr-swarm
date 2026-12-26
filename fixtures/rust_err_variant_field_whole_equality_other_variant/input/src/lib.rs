#[derive(Debug, PartialEq)]
pub enum DecodeError {
    InvalidChar { c: char, index: usize },
    OddLength { index: usize },
}

pub fn check_pair(bytes: &[u8], idx: usize) -> Result<u8, DecodeError> {
    let lower = bytes[1];
    if !lower.is_ascii_hexdigit() {
        return Err(DecodeError::InvalidChar {
            c: lower as char,
            index: idx + 2,
        });
    }
    Ok(lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_second_char_reports_its_index() {
        assert_eq!(
            check_pair(b"ag", 2).unwrap_err(),
            DecodeError::OddLength { index: 3 }
        );
    }
}

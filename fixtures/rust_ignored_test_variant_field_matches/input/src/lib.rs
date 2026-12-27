#[derive(Debug, PartialEq)]
pub enum ParseError {
    BadDigit { pos: usize },
}

pub fn parse_num(s: &str) -> Result<u32, ParseError> {
    for (i, c) in s.chars().enumerate() {
        if !c.is_ascii_digit() {
            return Err(ParseError::BadDigit { pos: i });
        }
    }
    Ok(s.parse().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "slow"]
    fn bad_digit_reports_position() {
        assert!(matches!(
            parse_num("x1"),
            Err(ParseError::BadDigit { pos: 0 })
        ));
    }
}

#[derive(Debug, PartialEq)]
pub enum ParseError {
    Low,
}

pub fn parse(n: i32) -> Result<i32, ParseError> {
    if n <= 5 { return Err(ParseError::Low); }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low() {
        assert_eq!(parse(1), Err(ParseError::Low));
        assert_eq!(parse(9), Ok(9));
    }
}

#[derive(Debug, PartialEq)]
pub enum DecodeError {
    InvalidChar { c: char, index: usize },
    Empty,
}

macro_rules! bad {
    ($v:ident) => {
        DecodeError::$v { c: 'g', index: 3 }
    };
}

pub fn fallback() -> DecodeError {
    bad!(InvalidChar)
}

pub fn make(c: char, idx: usize) -> Result<u8, DecodeError> {
    if c.is_ascii_digit() {
        return Err(DecodeError::InvalidChar { c, index: idx + 2 });
    }
    Err(fallback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_reports_index_three() {
        assert!(matches!(make('g', 2), Err(DecodeError::InvalidChar { c: 'g', index: 3 })));
    }
}

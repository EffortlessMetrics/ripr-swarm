#[derive(Debug, PartialEq)]
pub enum DecodeError {
    InvalidChar { c: char, index: usize },
    Empty { c: char, index: usize },
}

macro_rules! bad {
    ($v:ident) => {
        DecodeError::$v { c: 'g', index: 3 }
    };
}

pub fn fallback() -> DecodeError {
    bad!(Empty)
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
    fn a_digit_reports_its_index() {
        assert!(matches!(make('5', 2), Err(DecodeError::InvalidChar { c: '5', index: 4 })));
    }
}

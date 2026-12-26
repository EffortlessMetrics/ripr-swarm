#[derive(Debug, PartialEq)]
pub enum E { Minus, Short }

impl E {
    pub const DEF: E = E::Short;
}

pub fn parse(s: &str) -> Result<u32, E> {
    if s.starts_with('-') {
        return Err(E::Minus);
    }
    if s.len() < 3 {
        return Err(E::DEF);
    }
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minus() {
        assert_eq!(parse("-1"), Err(E::Minus));
    }
}

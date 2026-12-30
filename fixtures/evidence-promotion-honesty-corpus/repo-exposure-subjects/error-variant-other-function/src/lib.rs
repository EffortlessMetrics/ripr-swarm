#[derive(Debug, PartialEq)]
pub enum E {
    Empty,
    Odd,
}

pub fn c(x: &[u8]) -> Result<(), E> {
    if x.is_empty() {
        return Err(E::Empty);
    }
    Ok(())
}

pub fn b(x: &[u8]) -> Result<(), E> {
    if x.is_empty() {
        return Err(E::Empty);
    }
    if x.len() % 2 != 0 {
        return Err(E::Odd);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_rejects_empty() {
        assert_eq!(c(&[]), Err(E::Empty));
    }

    #[test]
    fn b_accepts_a_pair() {
        assert_eq!(b(&[1, 2]), Ok(()));
    }
}

#[derive(Debug, PartialEq)]
pub enum CartError {
    Full(usize),
}

pub fn check(n: usize) -> Result<(), CartError> {
    if n >= 3 {
        return Err(CartError::Full(n + 2));
    }
    Ok(())
}

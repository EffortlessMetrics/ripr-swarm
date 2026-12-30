#[derive(Debug, PartialEq)]
pub enum CartError {
    Full(usize),
}

pub fn check(xs: &[usize]) -> Result<(), CartError> {
    for (idx, v) in xs.iter().enumerate() {
        if *v >= 3 {
            return Err(CartError::Full(idx + 2));
        }
    }
    Ok(())
}

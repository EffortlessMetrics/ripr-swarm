#[derive(Debug, PartialEq)]
pub enum PayError {
    Other,
    Code(u32),
}

pub fn pay(amount: u32) -> Result<u32, PayError> {
    if amount == 0 {
        return Err(
            PayError::Other,
        );
    }
    if amount > 1000 {
        return Err(
            PayError::Code(8),
        );
    }
    Ok(amount)
}

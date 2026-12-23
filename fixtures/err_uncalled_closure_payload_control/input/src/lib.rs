#[derive(Debug, PartialEq)]
pub enum PayError {
    Declined,
    Code(u32),
}

pub fn pay(amount: u32) -> Result<u32, PayError> {
    let _retry = || -> Result<u32, PayError> {
        return Err(
            PayError::Code(8),
        );
    };
    if amount > 1000 {
        return Err(PayError::Code(8));
    }
    if amount == 0 {
        return Err(PayError::Declined);
    }
    Ok(amount)
}

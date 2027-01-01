#[derive(Debug, PartialEq)]
pub enum OrderError {
    TooMany(u32),
}

pub fn check(count: u32) -> Result<u32, OrderError> {
    if count > 50 {
        return Err(OrderError::TooMany(2));
    }
    Ok(count)
}

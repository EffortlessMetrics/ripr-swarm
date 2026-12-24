#[derive(Debug, PartialEq)]
pub enum OrderError {
    Huge(u32),
    TooMany(u32),
}

pub fn check(count: u32) -> Result<u32, OrderError> {
    if count > 90 {
        Err(OrderError::Huge(9))
    } else if count > 50 {
        Err(OrderError::TooMany(2))
    } else {
        Ok(count)
    }
}

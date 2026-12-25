#[derive(Debug, PartialEq)]
pub enum OrderError {
    Empty,
    TooMany(u32),
}

pub fn check(count: u32) -> Result<u32, OrderError> {
    if count == 0 {
        return Err(OrderError::Empty);
    }
    if count > 3 {
        return Err(OrderError::TooMany(2));
    }
    Ok(count)
}

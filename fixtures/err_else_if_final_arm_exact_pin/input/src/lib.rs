#[derive(Debug, PartialEq)]
pub enum OrderError {
    TooFew(u32),
}

pub fn check(count: u32) -> Result<u32, OrderError> {
    if count > 9 {
        Ok(9)
    } else if count > 3 {
        Ok(count)
    } else {
        Err(OrderError::TooFew(2))
    }
}

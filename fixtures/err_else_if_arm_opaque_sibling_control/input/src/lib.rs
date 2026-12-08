#[derive(Debug, PartialEq)]
pub enum OrderError {
    Huge(u32),
    TooMany(u32),
}

pub fn check(count: u32) -> Result<u32, OrderError> {
    if count > 9 {
        Err(huge())
    } else if count > 3 {
        Err(OrderError::TooMany(2))
    } else {
        Ok(count)
    }
}

fn huge() -> OrderError {
    OrderError::TooMany(2)
}

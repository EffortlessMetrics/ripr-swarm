#[derive(Debug, PartialEq)]
pub enum AmountError {
    Negative(usize),
    NotANumber,
}

pub fn parse_amount(text: &str) -> Result<u32, AmountError> {
    if text.starts_with('-') {
        return Err(AmountError::Negative(0));
    }
    text.parse::<u32>()
        .map_err(|_| AmountError::Negative(0))
        .map_err(|_| AmountError::NotANumber)
}

#[derive(Debug, PartialEq)]
pub enum AmountError {
    Negative(usize),
    NotANumber,
}

pub struct Digits<'a>(&'a str);

impl Digits<'_> {
    pub fn map_err(self, _convert: fn(()) -> AmountError) -> Result<u32, AmountError> {
        self.0.parse().or(Err(AmountError::Negative(0)))
    }
}

pub fn parse_amount(text: &str) -> Result<u32, AmountError> {
    if text.starts_with('-') {
        return Err(AmountError::Negative(0));
    }
    Digits(text).map_err(|_| AmountError::NotANumber)
}

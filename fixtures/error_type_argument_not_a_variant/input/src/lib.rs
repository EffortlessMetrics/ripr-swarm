#[derive(Debug, PartialEq)]
pub enum Error {
    Empty,
    Bad,
}

pub fn level(text: &str) -> Result<u64, Error> {
    if text.is_empty() {
        return Err(Error::Empty);
    }
    Ok(text.len() as u64)
}

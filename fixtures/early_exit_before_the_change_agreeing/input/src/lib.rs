use std::num::ParseIntError;

pub fn padded(text: &str) -> Result<u32, ParseIntError> {
    let n: u32 = text.trim().parse()?;
    Ok(n + 2)
}

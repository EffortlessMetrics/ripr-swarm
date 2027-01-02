#[derive(Debug, PartialEq)]
pub struct ReadError {
    pub code: u32,
    pub text: String,
}

pub fn check(line: &str) -> Result<u32, ReadError> {
    let size = line.len() as u32;
    if size > 3 {
        return Err(ReadError { code: size + 1, text: "line too long".to_string() });
    }
    Ok(size)
}

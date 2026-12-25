#[derive(Debug, PartialEq)]
pub enum E {
    Invalid(usize),
    Other,
}

pub fn parse(s: &str) -> Result<u32, E> {
    if s == "-1" {
        return Err(E::Invalid(0));
    }
    s.parse().map_err(|_| E::Invalid(0))
}

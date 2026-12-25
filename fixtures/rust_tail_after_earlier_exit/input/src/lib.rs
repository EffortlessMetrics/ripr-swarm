#[derive(Debug, PartialEq)]
pub enum E { Invalid(usize), Other }

pub fn parse(s: &str) -> Result<u32, E> {
    if s.starts_with('-') {
        return Err(E::Invalid(0));
    }
    s.parse().ok()
        .ok_or(E::Invalid(0))
        .ok()
        .ok_or(E::Other)
}

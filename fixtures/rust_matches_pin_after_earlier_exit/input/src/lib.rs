#[derive(Debug, PartialEq)]
pub enum E {
    Negative,
    TooBig,
}

pub fn check(n: i32) -> Result<i32, E> {
    if n < 0 {
        return Err(E::Negative);
    }
    if n > 100 {
        return Err(E::Negative);
    }
    Ok(n)
}

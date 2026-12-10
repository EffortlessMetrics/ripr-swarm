use std::ops::Add;

#[derive(Debug, PartialEq)]
pub enum CartError {
    Full(usize),
}

pub struct Score(pub usize);

impl Add<usize> for Score {
    type Output = usize;

    fn add(self, extra: usize) -> usize {
        (self.0 + extra).min(3)
    }
}

pub type Count = Score;

pub fn check(n: Count) -> Result<(), CartError> {
    if n.0 >= 3 {
        return Err(CartError::Full(n + 2));
    }
    Ok(())
}

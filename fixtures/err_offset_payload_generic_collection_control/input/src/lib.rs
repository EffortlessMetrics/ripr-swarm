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

pub trait Lenny {
    fn len(&self) -> Score;
}

pub struct Cart {
    pub items: std::vec::Vec<u32>,
}

impl Cart {
    pub fn add<Vec: Lenny>(&mut self, n: &Vec) -> Result<(), CartError> {
        return Err(CartError::Full(n.len() + 2));
    }
}

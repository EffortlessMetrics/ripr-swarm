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

pub trait CapAdd: Add<usize, Output = usize> + Copy {}

impl Add<usize> for &Score {
    type Output = usize;

    fn add(self, extra: usize) -> usize {
        (self.0 + extra).min(3)
    }
}

impl CapAdd for &Score {}

pub struct Cart {
    pub items: std::vec::Vec<u32>,
}

impl Cart {
    pub fn add<u32: CapAdd>(&mut self, n: u32) -> Result<(), CartError> {
        if self.items.len() >= 3 {
            return Err(CartError::Full(n + 2));
        }
        Ok(())
    }
}

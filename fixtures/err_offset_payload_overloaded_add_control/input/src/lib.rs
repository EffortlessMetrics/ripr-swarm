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

pub struct Cart {
    pub items: Vec<u32>,
}

impl Cart {
    pub fn add(&mut self, item: u32) -> Result<(), CartError> {
        if self.items.len() >= 3 {
            return Err(CartError::Full(Score(self.items.len()) + 2));
        }
        self.items.push(item);
        Ok(())
    }
}

#[macro_use]
extern crate impl_ops;

#[derive(Debug, PartialEq)]
pub enum CartError {
    Full(usize),
}

pub struct Score(pub usize);

impl_op_ex!(+ |a: Score, b: usize| -> usize { (a.0 + b).min(3) });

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

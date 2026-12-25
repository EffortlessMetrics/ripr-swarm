use scores::Score;

#[derive(Debug, PartialEq)]
pub enum CartError {
    Full(usize),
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

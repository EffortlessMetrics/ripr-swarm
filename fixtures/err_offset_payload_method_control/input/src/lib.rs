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
            return Err(CartError::Full((self.items.len()).min(9)));
        }
        self.items.push(item);
        Ok(())
    }
}

#[derive(Default, Clone)]
pub struct Inventory {
    stock: u32,
    low: bool,
}

#[derive(Debug, PartialEq)]
pub struct Receipt {
    pub remaining: u32,
}

impl Inventory {
    pub fn receive(&mut self, qty: u32) {
        self.stock += qty;
        self.refresh_low_stock();
    }

    fn refresh_low_stock(&mut self) {
        self.low = self.stock < 10;
    }

    pub fn ship(&mut self, qty: u32) -> Receipt {
        self.stock -= qty;
        Receipt { remaining: self.stock }
    }

    pub fn is_low(&self) -> bool {
        self.low
    }
}

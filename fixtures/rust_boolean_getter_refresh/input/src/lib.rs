#[derive(Default)]
pub struct Inventory {
    stock: u32,
    low: bool,
}

impl Inventory {
    pub fn receive(&mut self, qty: u32) {
        self.stock += qty;
        self.refresh_low_stock();
    }

    fn refresh_low_stock(&mut self) {
        self.low = self.stock < 10;
    }

    pub fn is_low(&self) -> bool {
        self.low
    }
}

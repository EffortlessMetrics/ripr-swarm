#[derive(Debug, PartialEq)]
pub enum Event {
    Received { qty: u32 },
}

#[derive(Default)]
pub struct Store {
    stock: u32,
    low: bool,
    log: Vec<Event>,
}

impl Store {
    pub fn receive(&mut self, qty: u32) {
        self.stock += qty;
        self.log.push(Event::Received { qty });
        set_low(&mut self.low, self.stock);
    }

    pub fn history(&self) -> &[Event] {
        &self.log
    }

    pub fn is_low(&self) -> bool {
        self.low
    }
}

pub fn set_low(low: &mut bool, stock: u32) {
    *low = stock < 5;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_records_receipts() {
        let mut s = Store::default();
        s.receive(3);
        assert_eq!(s.history(), &[Event::Received { qty: 3 }]);
    }
}

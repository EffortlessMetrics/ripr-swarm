#[derive(Debug, PartialEq, Clone)]
pub enum Event {
    Received { qty: u32 },
}

#[derive(Debug, PartialEq, Clone)]
pub struct Store {
    stock: u32,
    low: bool,
    log: Vec<Event>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            stock: 0,
            low: false,
            log: Vec::new(),
        }
    }
}

impl Store {
    pub fn receive(&mut self, qty: u32) {
        self.stock += qty;
        self.log.push(Event::Received { qty });
        util::elsewhere(self);
    }

    pub fn history(&self) -> &[Event] {
        &self.log
    }

    pub fn is_low(&self) -> bool {
        self.low
    }
}

pub mod util {
    use super::Store;

    pub fn elsewhere(_s: &mut Store) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_shadowed_binding() {
        let mut s = Store::default();
        s.receive(3);
        let h = s.stock;
        let h = s.history().to_vec();
        assert_eq!(h, vec![Event::Received { qty: 3 }]);
    }
}
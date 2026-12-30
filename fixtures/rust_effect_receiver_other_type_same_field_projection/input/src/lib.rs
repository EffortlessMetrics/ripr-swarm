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
        refresh_store(&mut *self);
    }

    pub fn history(&self) -> &[Event] {
        &self.log
    }

    pub fn is_low(&self) -> bool {
        self.low
    }
}

/// Another type with a field of the same name as the one `refresh_store`
/// writes.
#[derive(Debug, PartialEq)]
pub struct Other {
    pub log: Vec<Event>,
    pub stock: u32,
}

pub fn refresh_store(s: &mut Store) {
    s.log.push(Event::Received { qty: 0 });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_and_other_log() {
        let mut s = Store::default();
        s.receive(3);
        let o = Other { log: vec![Event::Received { qty: 3 }], stock: 3 };
        assert_eq!((s.stock, o.log), (3, vec![Event::Received { qty: 3 }]));
    }
}

pub struct Meta {
    kind: u8,
}

impl Meta {
    pub fn new(kind: u8) -> Self {
        Meta { kind }
    }

    pub fn discount(&self, price: u32) -> u32 {
        if price >= 100 && self.kind > 0 {
            price - 10
        } else {
            price
        }
    }
}

pub struct Flag {
    kind: u8,
}

impl Flag {
    pub fn new(kind: u8) -> Self {
        Flag { kind }
    }

    pub fn discount(&self, price: u32) -> u32 {
        if price > 100 && self.kind > 0 {
            price - 10
        } else {
            price
        }
    }
}

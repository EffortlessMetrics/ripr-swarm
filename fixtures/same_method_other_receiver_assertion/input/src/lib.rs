pub struct Meta {
    kind: u32,
}

impl Meta {
    pub fn new(kind: u32) -> Self {
        Meta { kind }
    }

    pub fn discount(&self, price: u32) -> u32 {
        if price >= 100 {
            price - 10
        } else {
            price
        }
    }
}

pub struct Flag {
    kind: u32,
}

impl Flag {
    pub fn new(kind: u32) -> Self {
        Flag { kind }
    }

    pub fn discount(&self, price: u32) -> u32 {
        if price > 100 {
            price - 10
        } else {
            price
        }
    }
}

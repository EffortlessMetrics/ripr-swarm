#[derive(Debug, PartialEq)]
pub struct Bag {
    pub items: Vec<u32>,
}

pub struct Wrapper<T> {
    pub v: Vec<T>,
}

impl Bag {
    pub fn new() -> Self {
        Bag { items: Vec::new() }
    }

    pub fn add(&mut self, x: u32) {
        self.items.push(x);
    }
}

pub fn make_bag(x: u32) -> Bag {
    let mut bag = Bag::new();
    bag.add(x);
    bag
}

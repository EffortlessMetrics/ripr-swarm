pub struct Bag {
    pub items: Vec<u32>,
}

impl Bag {
    pub fn new() -> Self {
        Bag { items: Vec::new() }
    }

    pub fn add(&mut self, x: u32) {
        self.items.push(x);
    }

    pub fn with(mut self, x: u32) -> Self {
        self.add(x);
        self
    }
}

pub fn make_bag(x: u32) -> Bag {
    let mut bag = Bag::new();
    bag.add(x);
    bag
}

pub fn fill(bag: &mut Bag, x: u32) {
    bag.add(x);
}

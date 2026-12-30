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
}

pub fn make_bag(x: u32) -> Bag {
    let mut bag = Bag::new();
    bag.add(x);
    bag
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adds_the_next_number() {
        let mut bag = Bag::new();
        bag.add(20);
        assert_eq!(&bag.items[..], &make_bag(20).items[..]);
    }
}

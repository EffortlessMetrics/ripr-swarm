#[derive(Clone, Debug, PartialEq)]
pub struct Cart {
    pub items: u32,
    pub notes: Vec<u32>,
}

pub fn boxes(cart: &Cart) -> u32 {
    cart.items + 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubling_and_adding_differ() {
        let cart = Cart {
            items: 5,
            notes: vec![],
        };
        assert_eq!(boxes(&cart), 7);
    }
}

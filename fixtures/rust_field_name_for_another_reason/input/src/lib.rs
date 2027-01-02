pub struct Item {
    pub size: u32,
    pub cap: u32,
}

impl Item {
    pub fn total(&self) -> u32 {
        self.size + self.cap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn total_has_two_digits() {
        let item = Item { size: 9, cap: 5 };
        let size = item.total().to_string().len();
        assert_eq!(size, 2);
    }
}

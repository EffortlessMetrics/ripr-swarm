pub struct Unicode(pub u32);

impl Unicode {
    pub fn doubled(&self) -> u32 {
        self.0 + 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn doubles() {
        assert_eq!(Unicode(5).doubled(), 10);
    }
}

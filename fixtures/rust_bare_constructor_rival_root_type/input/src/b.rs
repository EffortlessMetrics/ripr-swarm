pub struct Wrap(pub u32);

impl Wrap {
    pub fn doubled(&self) -> u32 {
        self.0 * 3
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn b_doubles() {
        assert_eq!(Wrap(4).doubled(), 12);
    }
}

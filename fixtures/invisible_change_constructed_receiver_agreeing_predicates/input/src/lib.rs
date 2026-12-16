pub struct ByteSize(pub u64);

impl ByteSize {
    pub fn b(n: u64) -> ByteSize {
        let n = n + 1;
        ByteSize(n)
    }

    pub fn is_zero(&self) -> bool {
        self.0 == 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zero() {
        assert_eq!(ByteSize::b(0).is_zero(), false);
    }
}

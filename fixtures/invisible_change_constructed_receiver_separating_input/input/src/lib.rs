pub struct ByteSize(pub u64);

impl ByteSize {
    pub fn b(n: u64) -> ByteSize {
        let n = n + 1;
        ByteSize(n)
    }

    pub fn part(&self) -> u64 {
        self.0 / 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parts() {
        assert_eq!(ByteSize::b(3).part(), 1);
    }
}

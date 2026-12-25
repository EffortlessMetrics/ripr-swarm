#[derive(Clone, Copy)]
pub struct ByteSize(pub u64);

impl ByteSize {
    pub fn part(&self) -> u64 {
        self.0 / 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parts() {
        let size = ByteSize(4);
        assert_eq!(size.part(), 1);
    }
}

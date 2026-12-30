pub struct Counter {
    pub steps: u64,
}

impl Counter {
    pub fn next(&self) -> Option<u64> {
        Some(self.steps + 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_versions_agree() {
        let counter = Counter { steps: 2 };
        assert_eq!(counter.next(), Some(4));
    }
}

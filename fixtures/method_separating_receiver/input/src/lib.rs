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
    fn the_versions_differ() {
        let counter = Counter { steps: 5 };
        assert_eq!(counter.next(), Some(7));
    }
}

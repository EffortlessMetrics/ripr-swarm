pub struct Counter {
    pub steps: u64,
}

impl Counter {
    pub fn grow(&mut self) {
        self.steps += 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_versions_differ() {
        let mut counter = Counter { steps: 5 };
        counter.grow();
        assert_eq!(counter.steps, 7);
    }
}

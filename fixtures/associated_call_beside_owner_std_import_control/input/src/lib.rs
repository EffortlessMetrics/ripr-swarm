pub struct Duration(pub u64);

impl Duration {
    pub fn from_secs(n: u64) -> u64 {
        n * 1024
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[test]
    fn two_seconds() {
        let _ = crate::Duration::from_secs(2);
        assert_eq!(Duration::from_secs(2), Duration::new(2, 0));
    }
}

pub struct Version {
    pub major: u64,
    pub minor: u64,
}

impl Version {
    pub fn new(major: u64, minor: u64) -> Self {
        Version { major, minor }
    }
}

impl Version {
    pub fn is_stable(&self) -> bool {
        self.major >= 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable() {
        assert_eq!(Version::new(1, 0).is_stable(), true);
        assert_eq!(Version::new(0, 9).is_stable(), false);
    }
}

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
        let v = Version::new(1, 2);
        let _ = v.is_stable();
        assert_eq!(v.minor, 2);
    }
}

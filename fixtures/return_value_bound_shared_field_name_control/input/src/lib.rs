pub struct Version {
    pub major: u64,
    pub minor: u64,
}

impl Version {
    pub fn new(major: u64, minor: u64) -> Self {
        Version { major, minor }
    }

    pub fn next_major(&self) -> u64 {
        self.major + 1
    }
}

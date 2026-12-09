pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub pre: String,
}

impl Version {
    pub fn new(major: u64, minor: u64, pre: &str) -> Self {
        Version {
            major,
            minor,
            pre: pre.to_string(),
        }
    }

    pub fn is_stable(&self) -> bool {
        self.major >= 1 && self.pre.is_empty()
    }
}

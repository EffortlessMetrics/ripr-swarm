pub struct Version {
    pub major: u64,
    pub pre: String,
}

impl Version {
    pub fn new(major: u64) -> Self {
        Version { major, pre: String::new() }
    }

    pub fn is_stable(&self) -> bool {
        self.major >= 1 && self.pre.is_empty()
    }
}

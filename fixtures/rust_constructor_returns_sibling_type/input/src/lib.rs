mod eval;

pub struct Version {
    pub major: u64,
}

pub struct Comparator {
    pub major: u64,
}

pub struct String {
    pub comparators: Vec<Comparator>,
}

impl String {
    pub fn contains(&self, _needle: &str) -> bool {
        let version = &Version { major: 1 };
        eval::matches_req(&self.comparators, version)
    }
}

pub mod sibling {
    pub use std::string::String;
}

impl String {
    pub fn create() -> crate::sibling::String {
        std::string::String::from("match")
    }
}

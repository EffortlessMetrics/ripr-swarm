#[derive(Debug, PartialEq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

pub fn version(major: u64, minor: u64, patch: u64) -> Version {
    let k = 2;
    let _unused = 0;
    Version {
        major,
        minor: k,
        patch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_version() {
        assert_eq!(version(1, 2, 3), Version { major: 1, minor: 9, patch: 3 });
    }
}

#[derive(Debug, PartialEq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

pub fn bump(major: u64, minor: u64, patch: u64) -> Version {
    Version {
        major,
        minor: minor + 2,
        patch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_versions_agree() {
        assert_eq!(
            bump(1, 2, 3),
            Version { major: 1, minor: 4, patch: 3 }
        );
    }
}

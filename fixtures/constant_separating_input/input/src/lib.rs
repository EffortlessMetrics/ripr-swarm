pub const CASE: u64 = 5;

pub fn packed(items: u64) -> u64 {
    items + 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_versions_differ() {
        assert_eq!(packed(CASE), 7);
    }
}

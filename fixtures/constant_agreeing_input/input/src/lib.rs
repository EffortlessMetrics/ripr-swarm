pub const PAIR: u64 = 2;

pub fn packed(items: u64) -> u64 {
    items + 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_versions_agree() {
        assert_eq!(packed(PAIR), 4);
    }
}

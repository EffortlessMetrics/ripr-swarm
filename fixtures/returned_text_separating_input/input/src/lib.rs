pub fn label(n: u64) -> String {
    format!("v{}", n + 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_versions_differ() {
        assert_eq!(label(5), "v7");
    }
}

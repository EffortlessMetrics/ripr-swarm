pub fn max(a: &[u32]) -> u32 {
    a.iter().copied().max().unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks() {
        assert_eq!(max(&[3, 9]), 9);
    }
}

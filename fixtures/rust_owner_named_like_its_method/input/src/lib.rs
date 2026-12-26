pub fn max(a: &[u32]) -> u32 {
    a.iter().copied().max().unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u32> {
        vec![3, 9]
    }

    #[test]
    fn checks() {
        assert_eq!(max(&sample()), 9);
    }
}

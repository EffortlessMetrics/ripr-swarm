pub fn f(n: u32) -> u32 { if n > 5 { 3 } else { 2 } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_returns_two() {
        assert_eq!(f(5), 2);
    }
}

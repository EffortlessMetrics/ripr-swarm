pub fn level(n: usize) -> Option<usize> {
    if n <= 5 { Some(n) } else { None }
}

pub fn to_level(n: usize) -> Option<usize> {
    level(n.min(4))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_to_level() {
        assert_eq!(Some(1), to_level(1));
        assert_eq!(Some(4), to_level(5));
    }
}

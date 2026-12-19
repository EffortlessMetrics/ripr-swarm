pub fn from_usize(n: usize) -> Option<usize> {
    if n <= 5 { Some(n) } else { None }
}

pub fn increment(current: usize) -> usize {
    from_usize(current + 2).unwrap()
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_up() {
        assert_eq!(super::increment(3), 5);
    }
}

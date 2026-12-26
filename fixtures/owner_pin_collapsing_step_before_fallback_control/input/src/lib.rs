pub fn from_usize(value: usize) -> Option<usize> {
    if value < 10 { Some(value) } else { None }
}

pub fn increment(current: usize) -> usize {
    from_usize(current + 2).max(Some(9)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_input_gives_nine() {
        assert_eq!(increment(100), 9);
    }
}

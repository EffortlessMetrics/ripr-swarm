pub fn from_usize(value: usize) -> Option<usize> {
    if value < 10 { Some(value) } else { None }
}

pub fn increment(current: usize) -> usize {
    from_usize(current + 2).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_becomes_five() {
        assert_eq!(increment(3), 5);
    }
}

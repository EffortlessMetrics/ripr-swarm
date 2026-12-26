pub fn tally<T: Copy + Into<i64>>(xs: &[T]) -> usize {
    xs.iter().filter(|&&x| x.into() >= 0).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tallies() {
        assert_eq!(tally::<i32>(&[0, 3]), 1);
    }
}

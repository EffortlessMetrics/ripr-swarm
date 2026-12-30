/// The sum of every value.
pub fn total(values: &[u8]) -> u8 {
    let mut out = 0;
    for value in values {
        out += value;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::total;

    #[test]
    fn no_values_give_zero() {
        assert_eq!(total(&[]), 0);
    }
}

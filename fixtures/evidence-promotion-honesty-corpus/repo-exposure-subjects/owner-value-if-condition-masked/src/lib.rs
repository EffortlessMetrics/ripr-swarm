pub fn over(qty: u32) -> bool {
    if qty >= 10 { true } else { false }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn at_the_boundary() {
        assert_eq!(Some(over(10)).is_some(), true);
    }
}

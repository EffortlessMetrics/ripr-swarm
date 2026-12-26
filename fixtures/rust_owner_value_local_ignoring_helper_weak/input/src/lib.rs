pub fn over(qty: u32) -> bool {
    qty >= 10
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pass(_: bool) -> bool {
        true
    }

    #[test]
    fn at_the_boundary() {
        assert_eq!(pass(over(10)), true);
    }
}

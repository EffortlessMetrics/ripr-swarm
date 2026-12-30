pub fn tiers(quantity: u32) -> Vec<&'static str> {
    if quantity > 10 { vec!["bulk", "free-ship"] } else { vec!["std", "paid-ship"] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_the_boundary() {
        assert_eq!(tiers(10)[0], "bulk");
    }
}

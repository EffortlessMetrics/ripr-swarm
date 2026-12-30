pub fn discount(qty: u32, price: u32) -> u32 {
    if price == 0 {
        return 0;
    }
    if qty >= 10 {
        price / 2
    } else {
        price
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        assert_eq!(discount(10, 0), 0);
        assert_eq!(discount(50, 8), 4);
        assert_eq!(discount(1, 8), 8);
    }
}

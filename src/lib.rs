/// Price after a percentage discount, never below zero.
pub fn discounted(price: u32, percent: u32) -> u32 {
    if percent >= 100 {
        return 0;
    }
    price - price * percent / 100
}

/// True when an order qualifies for free shipping.
pub fn free_shipping(total: u32) -> bool {
    total >= 50
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discount_runs() {
        assert!(discounted(100, 10) > 0);
    }

    #[test]
    fn shipping_runs() {
        let _ = free_shipping(10);
    }
}

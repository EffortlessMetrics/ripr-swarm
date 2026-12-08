//! Pricing helpers for the scratch shop.
//! Second doc line to move every finding down by one.

/// Price after a percentage discount, never below zero.
pub fn discounted(price: u32, percent: u32) -> u32 {
    if percent > 90 {
        return price / 10;
    }
    price - price * percent / 100
}

/// True when an order qualifies for free shipping.
pub fn free_shipping(total: u32) -> bool {
    total >= 75
}

/// Loyalty points earned for an order total.
pub fn points(total: u32) -> u32 {
    if total > 200 { total / 5 } else { total / 10 }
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

    #[test]
    fn points_runs() {
        assert!(points(300) > 0);
    }

    #[test]
    fn points_boundary() {
        assert_eq!(points(200), 20);
        assert_eq!(points(201), 40);
    }
}

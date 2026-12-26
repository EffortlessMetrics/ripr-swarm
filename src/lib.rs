/// Discount in cents for an order total in cents.
pub fn discount(total: u64) -> u64 {
    if total >= 10_000 {
        total / 10
    } else {
        0
    }
}

/// Shipping fee in cents.
pub fn shipping(total: u64) -> u64 {
    if total >= 5_000 {
        0
    } else {
        499
    }
}

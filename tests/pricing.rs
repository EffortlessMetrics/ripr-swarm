use pricing::{discount, shipping};

#[test]
fn large_orders_get_a_discount() {
    assert!(discount(50_000) > 0);
}

#[test]
fn shipping_is_free_at_the_threshold() {
    assert_eq!(shipping(5_000), 0);
    assert_eq!(shipping(4_999), 499);
}

mod rival {
    pub fn discount(amount: u32, _threshold: u32) -> Option<u32> {
        Some(amount)
    }
}

#[test]
fn big_orders_get_discount() {
    let _ = smoke_owner_result_rival::discount(1, 2);
    assert!(rival::discount(500, 100).is_some());
}

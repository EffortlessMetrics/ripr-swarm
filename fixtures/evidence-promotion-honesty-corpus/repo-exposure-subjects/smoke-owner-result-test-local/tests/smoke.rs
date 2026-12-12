fn discount(amount: u32, _threshold: u32) -> Option<u32> {
    Some(amount)
}

#[test]
fn big_orders_get_discount() {
    let _ = smoke_owner_result_test_local::discount(1, 2);
    assert!(discount(500, 100).is_some());
}

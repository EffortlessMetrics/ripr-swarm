#[test]
fn big_orders_get_discount() {
    assert!(smoke_owner_result_statement_if::discount(500, 100).is_some());
}

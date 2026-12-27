use changed_guard_no_call_separates_fixture::discounted;

#[test]
fn guest_order_at_the_threshold_pays_full_price() {
    let member = false;
    assert_eq!(discounted(10_000, member), 10_000);
}

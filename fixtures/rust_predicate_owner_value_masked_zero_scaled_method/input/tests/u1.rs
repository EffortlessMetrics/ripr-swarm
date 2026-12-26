use rust_predicate_owner_value_masked_zero_scaled_method_fixture::Meta;

#[test]
fn zero_scaled_comparison() {
    let m = Meta::new();
    assert_eq!(m.discount(100) * 0, 0);
}

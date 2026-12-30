use guarded_disjunction_other_operand_fixture::discounted;

#[test]
fn member_order_at_the_threshold_is_discounted() {
    assert_eq!(discounted(10_000, true), 9_000);
}

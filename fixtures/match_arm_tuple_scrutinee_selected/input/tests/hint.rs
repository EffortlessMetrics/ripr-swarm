#[test]
fn one_side_zero_hints_five() {
    assert_eq!(match_arm_tuple_scrutinee_selected::product_hint(None, Some(0)), Some(5));
}

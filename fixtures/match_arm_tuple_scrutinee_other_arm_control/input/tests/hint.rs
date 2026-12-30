#[test]
fn both_sides_multiply() {
    assert_eq!(match_arm_tuple_scrutinee_other_arm_control::product_hint(Some(2), Some(3)), Some(6));
}

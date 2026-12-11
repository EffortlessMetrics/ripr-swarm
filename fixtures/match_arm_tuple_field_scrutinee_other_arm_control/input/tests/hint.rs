#[test]
fn both_sides_multiply() {
    assert_eq!(match_arm_tuple_field_scrutinee_other_arm_control::carry_hint((3, Some(2)), (0, Some(4))), Some(8));
}

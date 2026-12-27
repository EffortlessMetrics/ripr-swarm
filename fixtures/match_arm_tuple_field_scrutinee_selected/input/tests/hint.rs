#[test]
fn one_zero_side_hints_one() {
    assert_eq!(match_arm_tuple_field_scrutinee_selected::carry_hint((3, None), (0, Some(0))), Some(1));
}

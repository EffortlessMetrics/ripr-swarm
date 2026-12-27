#[test]
fn one_zero_side_hints_one() {
    let a = (3, None);
    let b = (0, Some(0));
    let expected = Some(1);
    assert_eq!(match_arm_tuple_field_let_bound_args_selected::carry_hint(a, b), expected);
}

#[test]
fn no_carry_hints_two() {
    assert_eq!(match_arm_let_bound_tuple_return_selected::split_hint(None), (0, Some(2)));
}

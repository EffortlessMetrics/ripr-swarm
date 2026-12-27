#[test]
fn no_carry_hints_one() {
    assert_eq!(match_arm_let_bound_tuple_return_computed_control::split_hint(None), (1, Some(1)));
}

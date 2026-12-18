#[test]
fn both_sides_multiply() {
    let a: (usize, Option<usize>) = (3, None);
    let b = (0, Some(0));
    let a = (3, Some(2));
    let b = (0, Some(4));
    assert_eq!(match_arm_tuple_field_let_bound_args_shadowed_control::carry_hint(a, b), Some(8));
}

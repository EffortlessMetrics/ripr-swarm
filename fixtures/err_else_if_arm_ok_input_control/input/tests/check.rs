use err_else_if_arm_ok_input_control_fixture::check;

#[test]
fn a_small_count_is_accepted() {
    assert_eq!(check(2), Ok(2));
}

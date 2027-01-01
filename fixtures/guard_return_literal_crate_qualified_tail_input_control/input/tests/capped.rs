#[test]
fn over_the_limit_is_capped() {
    assert_eq!(guard_return_literal_crate_qualified_tail_input_control_fixture::capped(2), 2);
}

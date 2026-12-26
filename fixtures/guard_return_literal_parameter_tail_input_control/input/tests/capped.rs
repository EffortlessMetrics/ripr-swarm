use guard_return_literal_parameter_tail_input_control_fixture::capped;

#[test]
fn under_the_limit_passes_through() {
    assert_eq!(capped(2), 2);
}

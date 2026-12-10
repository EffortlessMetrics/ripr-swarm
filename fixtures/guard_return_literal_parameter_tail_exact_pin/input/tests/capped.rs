use guard_return_literal_parameter_tail_exact_pin_fixture::capped;

#[test]
fn over_the_limit_is_capped() {
    assert_eq!(capped(4), 11);
}

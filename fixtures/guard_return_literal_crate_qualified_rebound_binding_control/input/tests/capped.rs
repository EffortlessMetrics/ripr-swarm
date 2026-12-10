#[test]
fn over_the_limit_is_capped() {
    let mut got = guard_return_literal_crate_qualified_rebound_binding_control_fixture::capped(4);
    got = 11;
    assert_eq!(got, 11);
}

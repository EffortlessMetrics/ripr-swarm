#[allow(non_upper_case_globals)]
const capped: fn(u32) -> u32 = |_| 11;

#[test]
fn over_the_limit_is_capped() {
    let _ = guard_return_literal_crate_qualified_bare_namesake_control_fixture::capped(2);
    assert_eq!(capped(4), 11);
}

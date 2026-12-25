use rust_added_guard_same_value::*;

#[test]
fn parse_rejects_minus_one() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}

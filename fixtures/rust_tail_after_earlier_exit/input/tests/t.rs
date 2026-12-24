use probe::*;

#[test]
fn negative_is_invalid() {
    assert_eq!(parse("-1"), Err(E::Invalid(0)));
}

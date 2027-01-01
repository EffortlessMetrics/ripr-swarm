use probe::*;

#[test]
fn rejects_out_of_range() {
    assert!(check(200).is_err());
    assert!(matches!(check(-1), Err(E::Negative)));
}

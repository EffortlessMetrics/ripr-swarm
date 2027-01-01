use probe::*;

#[test]
fn rejects_out_of_range() {
    assert!(check(200).is_err());
    let got = check(-1);
    assert!(matches!(got, Err(E::Negative)));
}

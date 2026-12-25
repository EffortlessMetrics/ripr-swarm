use predicate_pairing_compound_assigned_binding::bucket;

#[test]
fn compounded() {
    let mut got = bucket(10);
    got /= 2;
    assert_eq!(got, 0);
}

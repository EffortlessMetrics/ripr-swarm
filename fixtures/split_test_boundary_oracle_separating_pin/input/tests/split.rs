use split_test_boundary_oracle_separating_pin_fixture::gate;

#[test]
fn boundary() {
    let _ = gate(101);
    let _ = gate(103);
}

#[test]
fn far() {
    assert_eq!(gate(101), false);
}

use returned_comparison_same_test_boundary_pin_fixture::gate;

#[test]
fn boundary() {
    assert_eq!(gate(10), true);
    assert_eq!(gate(9), false);
}

#[test]
fn far() {
    assert_eq!(gate(100), true);
}

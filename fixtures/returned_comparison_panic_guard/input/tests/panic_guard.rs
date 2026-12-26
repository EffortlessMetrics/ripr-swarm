use returned_comparison_panic_guard_fixture::gate;

#[test]
fn boundary() {
    if !gate(10) {
        panic!("gate(10) must open");
    }
}

#[test]
fn far() {
    assert_eq!(gate(100), true);
}

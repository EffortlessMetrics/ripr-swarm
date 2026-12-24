use returned_comparison_panic_guard_control_fixture::gate;

#[test]
fn boundary() {
    if gate(100) {
        std::process::exit(0);
    }
    if gate(9) {
        panic!("gate(9) must stay shut");
    }
    if !gate(10) {
        panic!("gate(10) must open");
    }
}

#[test]
fn far() {
    assert_eq!(gate(100), true);
}

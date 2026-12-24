fn applies(observed: u32, expected: u32) -> bool {
    observed <= expected
}

#[test]
fn matches_contract() {
    assert!(applies(4, 4));
    assert!(!applies(3, 4));
    assert!(!applies(5, 4));
}

use str_guard_early_return_exposed_fixture::similarity;

#[test]
fn both_empty_are_identical() {
    assert_eq!(similarity("", ""), 1.0);
}

use str_guard_early_return_skips_guard_fixture::similarity;

#[test]
fn equal_strings_are_identical() {
    assert_eq!(similarity("a", "a"), 1.0);
}

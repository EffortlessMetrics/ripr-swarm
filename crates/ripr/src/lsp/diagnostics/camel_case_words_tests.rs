#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::camel_case_words;

/// #10695: spoken gap/route names keep acronyms and digits intact and
/// never mangle values that are not plain identifiers.
#[test]
fn handles_acronyms_digits_and_non_identifiers() {
    for (input, want) in [
        ("MissingBoundaryAssertion", "Missing boundary assertion"),
        ("AddBoundaryAssertion", "Add boundary assertion"),
        ("HTTPError", "HTTP error"),
        ("ParseJSONBody", "Parse JSON body"),
        ("Add2Assertion", "Add2 assertion"),
        ("missing_value_assertion", "Missing value assertion"),
        ("Unknown", "Unknown"),
        ("PricingError::Boundary", "PricingError::Boundary"),
        ("tests/pricing.rs", "tests/pricing.rs"),
        ("", ""),
    ] {
        assert_eq!(camel_case_words(input), want, "input {input:?}");
    }
}

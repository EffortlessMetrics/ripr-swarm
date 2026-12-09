#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::plain_limitation_detail;

/// #14398: the bounded surface keeps the cause but not its schema code or
/// a repeated path; prose details pass through.
#[test]
fn plain_limitation_detail_drops_codes_and_repeated_paths() {
    assert_eq!(
        plain_limitation_detail(
            "rust_lexical_test_index_partial: unchanged lexical-fallback test file lost evidence: tests/opaque.rs",
            Some("tests/opaque.rs"),
        ),
        "unchanged lexical-fallback test file lost evidence"
    );
    assert_eq!(
        plain_limitation_detail(
            "static limit expression_nesting_budget: depth 2101 exceeds the 2000-level budget.",
            None,
        ),
        "depth 2101 exceeds the 2000-level budget"
    );
    assert_eq!(
        plain_limitation_detail("1 parser error(s): Unexpected token", Some("src/broken.ts")),
        "1 parser error(s): Unexpected token"
    );
    assert_eq!(
        plain_limitation_detail(
            "src/lib.rs: the Rust parser reported syntax errors.",
            Some("src/lib.rs"),
        ),
        "src/lib.rs: the Rust parser reported syntax errors"
    );
    // A code with nothing after it is kept rather than emptied.
    assert_eq!(plain_limitation_detail("some_code: ", None), "some_code: ");
}

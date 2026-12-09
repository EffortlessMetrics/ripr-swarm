#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::*;

#[test]
fn preserves_reveal_family_fallbacks() {
    let cases = [
        (
            OracleTextShape::ErrorPath,
            "assert_eq!(kind, Error::Denied);",
            true,
        ),
        (
            OracleTextShape::ErrorPath,
            "assert_eq!(kind, Success::Ready);",
            false,
        ),
        (
            OracleTextShape::SideEffect,
            "assert!(event.published);",
            true,
        ),
        (OracleTextShape::SideEffect, "assert!(result.ready);", false),
        (
            OracleTextShape::MemberAccess,
            "assert_eq!(item.id, 3);",
            true,
        ),
        (
            OracleTextShape::MemberAccess,
            "assert!(3.14_f64 > 0.0_f64);",
            false,
        ),
        (
            OracleTextShape::MemberAccess,
            "assert_eq!(msg, \"error.timeout\");",
            false,
        ),
        (
            OracleTextShape::MemberAccess,
            r#"assert_eq!(msg, "error.\"timeout");"#,
            false,
        ),
        (
            OracleTextShape::AssertionOrExpectation,
            "expect_send_called();",
            true,
        ),
        (
            OracleTextShape::AssertionOrExpectation,
            "record_send_call();",
            false,
        ),
    ];

    for (shape, text, expected) in cases {
        assert_eq!(
            has_oracle_text_shape(text, shape),
            expected,
            "text-shape classification mismatch for {shape:?} and {text}"
        );
    }
}

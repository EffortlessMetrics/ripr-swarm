#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::*;

#[test]
fn extract_identifier_tokens_filters_assertion_noise_and_sorts_tokens() {
    let tokens = extract_identifier_tokens(
        "assert_eq!(actual_total, expected_total); assert!(actual_total > threshold)",
    );

    assert_eq!(tokens, vec!["actual_total", "expected_total", "threshold"]);
}

#[test]
fn extract_identifier_tokens_deduplicates_repeated_observed_tokens() {
    let tokens = extract_identifier_tokens("value.unwrap(); assert_eq!(value, value)");

    assert_eq!(tokens, vec!["value"]);
}

#[test]
fn extract_identifier_tokens_keeps_unicode_alphanumeric_tokens() {
    let tokens = extract_identifier_tokens("assert_eq!(café_total, заказ_total);");

    assert_eq!(tokens, vec!["café_total", "заказ_total"]);
}

#[test]
fn extract_identifier_tokens_ignores_short_and_builtin_tokens() {
    let tokens = extract_identifier_tokens("let x = Ok(Some(id)); let flag = true;");

    assert_eq!(tokens, vec!["flag"]);
}

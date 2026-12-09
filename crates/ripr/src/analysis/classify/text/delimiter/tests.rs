#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::text"))]
use super::*;

#[test]
fn delimited_contents_at_handles_nested_calls_and_strings() {
    let text = r#"score(Ok("a)b"), other(1, 2))"#;

    let contents = delimited_contents_at(text, "score".len());

    assert_eq!(contents.as_deref(), Some(r#"Ok("a)b"), other(1, 2)"#));
}

#[test]
fn delimited_contents_at_returns_none_for_non_delimiter_or_unclosed_text() {
    assert_eq!(delimited_contents_at("score(value)", 0), None);
    assert_eq!(delimited_contents_at("score(value", "score".len()), None);
}

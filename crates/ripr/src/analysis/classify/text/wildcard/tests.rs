#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::text"))]
use super::*;

#[test]
fn accepts_wildcard_discards_across_whitespace_shapes() {
    for text in [
        "let _ = expr;",
        "let _: Ty = expr;",
        "let _ : Ty = expr;",
        "let _=expr;",
        "  let  _  =  expr;",
    ] {
        assert!(
            is_wildcard_discard_binding(text),
            "`{text}` must be a wildcard discard"
        );
    }
}

#[test]
fn rejects_named_bindings_and_non_binding_wildcards() {
    for text in [
        "let _value = expr;",
        "let __x = expr;",
        "let _;",
        "let_thing = expr;",
        "let mut _ = expr;",
        "_ = expr;",
    ] {
        assert!(
            !is_wildcard_discard_binding(text),
            "`{text}` must not be a wildcard discard"
        );
    }
}

#[test]
fn whitespace_is_the_rust_lexical_set_not_general_unicode() {
    // U+200E/U+200F are Pattern_White_Space (Rust lexical whitespace) but
    // lack the Unicode White_Space property; U+00A0 is the reverse. The
    // predicate follows the Rust lexer in both directions.
    assert!(is_wildcard_discard_binding("let\u{200E}_ = expr;"));
    assert!(is_wildcard_discard_binding("let\u{200F}_ = expr;"));
    assert!(!is_wildcard_discard_binding("let\u{00A0}_ = expr;"));
}

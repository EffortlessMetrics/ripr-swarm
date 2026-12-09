#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;

fn escapes(text: &str) -> bool {
    let parse = ast::SourceFile::parse(text, ra_ap_syntax::Edition::CURRENT);
    node_has_macro_escape(parse.tree().syntax())
}

#[test]
fn a_nested_literal_built_in_stays_an_escape_without_binding_proof() {
    // Premise: the same scan admits a nested `vec!`.
    assert!(!escapes("fn helper() { let _ = vec![vec![1]]; }"));
    // #14116: the callback-helper scan proves no binding, so a nested
    // `concat!` (which a local `macro_rules!` may turn into a `return`)
    // stays an escape there; only the admission scan reads it as plain.
    for text in [
        "fn helper() { let _ = vec![concat!(\"a\")]; }",
        "fn helper() { let _ = format!(\"{}\", env!(\"HOME\")); }",
        "fn helper() { let _ = vec![include_str!(\"x\")]; }",
    ] {
        assert!(escapes(text), "{text}");
    }
    assert!(
        LITERAL_NESTED_EXPANSIONS.iter().all(|name| {
            TRUSTED_MACRO_NAMES.contains(name) && !NESTED_EXPANSIONS.contains(name)
        })
    );
}

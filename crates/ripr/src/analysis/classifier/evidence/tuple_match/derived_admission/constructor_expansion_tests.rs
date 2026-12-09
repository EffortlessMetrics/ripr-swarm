#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classifier"))]
use super::constructor_expansions_unambiguous;

#[test]
fn opaque_item_and_statement_expansions_refuse_constructor_authority() {
    for source in [
        "generate!();",
        "mod root { generate!(); }",
        "fn owner() { generate!(); }",
        "macro_rules! generate { () => { fn Some() {} }; } generate!();",
        "macro_rules! generate { () => { fn r#Some() {} }; } generate!();",
    ] {
        assert!(!constructor_expansions_unambiguous(source), "{source}");
    }
}

#[test]
fn ordinary_constructors_and_confined_expression_expansions_keep_authority() {
    for source in [
        "fn owner() { let value = Some(1); let other = Ok::<_, ()>(value); }",
        "fn owner() { let value = expression!(); }",
        "fn owner() { assert_eq!(Some(1), Some(1)); let values = vec![1]; }",
        "macro_rules! unused { () => { fn Some() {} }; }",
    ] {
        assert!(constructor_expansions_unambiguous(source), "{source}");
    }
}

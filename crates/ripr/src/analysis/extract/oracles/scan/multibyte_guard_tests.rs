#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::{extract_assertions, references_whole_word};
use crate::domain::OracleKind;

#[test]
fn multibyte_comparison_operands_do_not_panic() {
    // #3284: the Linux CI panic — a guard comparing a multibyte
    // operand must classify (or reject) without byte-slicing inside
    // a character boundary.
    let guard = extract_assertions(
        "if actual != \"\u{2713}\" {\n    return Err(\"mismatch\");\n}\n",
        3,
    );
    assert!(
        guard
            .iter()
            .any(|fact| fact.kind == OracleKind::RelationalCheck),
        "multibyte guard must credit: {guard:?}"
    );
}

#[test]
fn whole_word_reference_steps_past_non_ascii_token_without_panicking() {
    // A rejected first occurrence of a binding that starts with a
    // multibyte char must advance by that char's width, not one byte.
    assert!(!references_whole_word("return new_заказ;", "заказ"));
    assert!(references_whole_word("return new_заказ + заказ;", "заказ"));
}

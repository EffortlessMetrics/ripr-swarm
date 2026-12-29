#![cfg(not(ripr_lib_test_skip = "analysis::classify::arm_selection"))]
use super::{body_without_own_name, test_fn_name_spelling_in_signature};
use crate::analysis::rust_index::TestSummary;

fn named_test(name: &str, body: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.to_string().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

fn signature_holds_no_owner_name(masked: &str, owner: &str) -> bool {
    let signature = masked.split('{').next().unwrap_or(masked);
    !signature.contains(owner)
}

#[test]
fn raw_test_name_in_signature_is_blanked_like_the_plain_name() {
    let body = "fn r#pick() { assert_eq!(super::pick(Kind::Beta), 3); }";
    let test = named_test("r#pick", body);
    let masked = body_without_own_name(&test, "pick");
    assert!(
        signature_holds_no_owner_name(&masked, "pick"),
        "masked signature: {masked}"
    );
    let plain = "fn pick() { assert_eq!(super::pick(Kind::Beta), 3); }";
    let test = named_test("pick", plain);
    let masked = body_without_own_name(&test, "pick");
    assert!(signature_holds_no_owner_name(&masked, "pick"));
    assert!(masked.contains("super::pick"));
}

#[test]
fn raw_owner_and_test_names_still_match() {
    let body = "fn r#try() { assert_eq!(super::r#try(), 1); }";
    let test = named_test("try", body);
    let masked = body_without_own_name(&test, "r#try");
    assert!(
        signature_holds_no_owner_name(&masked, "try"),
        "keyword raw name masked: {masked}"
    );
}

#[test]
fn a_nested_function_named_like_the_owner_is_not_blanked() {
    let body = "fn pick() { fn pick() -> u32 { 1 } assert_eq!(pick(Kind::Beta), 1); }";
    let test = named_test("pick", body);
    let masked = body_without_own_name(&test, "pick");
    assert!(
        masked.contains("fn pick() -> u32"),
        "nested fn stays: {masked}"
    );
}

#[test]
fn signature_scan_finds_raw_and_plain_fn_names_after_fn() {
    let signature = "#[test]\n    fn r#pick() ";
    assert_eq!(
        test_fn_name_spelling_in_signature(signature, "pick"),
        Some((signature.find("r#pick").unwrap(), 6))
    );
    let signature = "fn pick() ";
    assert_eq!(
        test_fn_name_spelling_in_signature(signature, "pick"),
        Some((signature.find("pick").unwrap(), 4))
    );
}

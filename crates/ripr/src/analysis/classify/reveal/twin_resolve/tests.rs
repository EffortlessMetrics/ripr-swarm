#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]
use super::*;

#[test]
fn unmasked_range_survives_comment_masking() {
    let source = "fn t() {\nfn make_bag(x: i32) -> Bag { /* hide */ raw_bag(x) }\nmake_bag(1);\n}";
    let masked = mask_comments_and_strings(source);
    assert_eq!(masked.len(), source.len());
    let call_at = source.find("make_bag(1)").unwrap_or(0);
    let body = twin_local_fn_body_at(source, "make_bag", call_at);
    assert!(
        body.as_ref().is_some_and(|extracted| {
            extracted.contains("raw_bag") && !extracted.contains("/*")
        })
    );
}

#[test]
fn i64_literal_rejects_malformed_suffix() {
    assert_eq!(twin_i64_from_numeric_literal("20_u32"), Some(20));
    assert_eq!(twin_i64_from_numeric_literal("12abc"), None);
}

#[test]
fn literal_args_keeps_else_arm_for_tail_if_without_dropping_prefix() {
    let body = "fn cond_bag(x: i32) -> Bag { if x > 100 { let mut b = Bag::new(); b.add(x); b } else { raw_bag(x as u32) } }";
    let narrowed = twin_body_for_literal_args(body, &[String::from("20")]);
    assert!(narrowed.contains("raw_bag"));
    assert!(!narrowed.contains("b.add"));
}

#[test]
fn call_site_args_through_field_access() {
    let rhs = "cond_bag(20).items";
    let from = rhs.find("cond_bag").unwrap_or(0);
    assert_eq!(twin_call_site_args(rhs, from, "cond_bag"), vec!["20"]);
}

#[test]
fn literal_args_skips_branch_narrow_without_fn_signature() {
    let body = "let n = compute(m); if m > 100 { owner() } else { raw() }";
    assert_eq!(
        twin_body_for_literal_args(body, &[String::from("20")]),
        body
    );
}

#[test]
fn imported_key_ignores_block_scoped_use() {
    let body = "fn t() {\n{ use crate::other::make_bag; }\nmake_bag(1);\n}";
    let call_at = body.find("make_bag(1)").unwrap_or(0);
    assert_eq!(twin_imported_callee_key_at(body, "make_bag", call_at), None);
}

#[test]
fn closure_shadow_requires_top_level_binding_before_call() {
    let body = "fn t() {\nassert_eq!(1, make_bag(1));\nlet make_bag = |x: u32| raw_bag(x);\n}";
    let call_at = body.find("make_bag(1)").unwrap_or(0);
    assert!(twin_local_closure_rhs_at(body, "make_bag", call_at).is_none());
}

#[test]
fn callee_lookup_skips_test_import_inside_helper_body() {
    let test = "fn t() { use crate::mk2 as make_bag; make_bag(1); }";
    let key = twin_callee_lookup_key_at(test, "make_bag", test.len(), false);
    assert_eq!(key, "make_bag");
}

#[test]
fn literal_args_refuses_if_else_with_owner_before_branch() {
    let body = "fn f(x: i32) -> Bag { let mut b = Bag::new(); b.add(x); if x > 100 { raw_bag(x as u32) } else { raw_bag(x as u32) } b }";
    let args = vec![String::from("20")];
    assert_eq!(twin_body_for_literal_args(body, &args), body);
}

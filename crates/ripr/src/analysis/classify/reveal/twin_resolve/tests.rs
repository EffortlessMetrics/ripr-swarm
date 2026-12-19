#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]
use super::*;

#[test]
fn unmasked_range_survives_comment_masking() {
    let source = "fn make_bag(x: i32) -> Bag { /* hide */ raw_bag(x) }";
    let masked = mask_comments_and_strings(source);
    assert_eq!(masked.len(), source.len());
    let body = twin_local_fn_body(source, "make_bag");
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

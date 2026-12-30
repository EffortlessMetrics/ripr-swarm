#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::super::{fold_function_value_with_helpers, observe_operand_overflow};
use super::{FoldHelpers, plain_header};
use std::collections::BTreeMap;

/// CodeRabbit on #18364: a body indexed with its visibility group kept
/// `pub(crate)` out of the plain headers, because the header stopped at
/// the group's parenthesis.
#[test]
fn a_visibility_group_does_not_end_the_header() {
    for body in [
        "fn inv(x: u32) -> u32 { 100 - x }",
        "pub fn inv(x: u32) -> u32 { 100 - x }",
        "pub(crate) fn inv(x: u32) -> u32 { 100 - x }",
        "pub(crate) const fn inv(x: u32) -> u32 { 100 - x }",
    ] {
        assert!(plain_header(body, "inv"), "{body}");
    }
    for body in [
        "pub(crate) fn inv<T>(x: T) -> T { x }",
        "pub(crate) async fn inv(x: u32) -> u32 { x }",
        "pub(crate) unsafe fn inv(x: u32) -> u32 { x }",
        "pub(in crate::a) fn inv(x: u32) -> u32 { x }",
        "pub(crate) fn other(x: u32) -> u32 { x }",
        "pub(crate) struct S(u32);",
    ] {
        assert!(!plain_header(body, "inv"), "{body}");
    }
}

/// #18353 with #17022: a folded helper's result has the return type, which can
/// be wider than every parameter. `wide(a) + 300` is 302 in `u32`, so passing
/// `u8::MAX` is not an overflow of the owner. The same sum on `a` itself is.
#[test]
fn a_helper_result_wider_than_the_parameters_is_not_an_operand_overflow() {
    let helpers = FoldHelpers {
        bodies: BTreeMap::from([(
            "wide".to_string(),
            "fn wide(a: u8) -> u32 { if a > 3 { 400 } else { 2 } }".to_string(),
        )]),
        ..FoldHelpers::default()
    };
    let overflowed = |body: &str| {
        let (value, overflowed) = observe_operand_overflow(|| {
            fold_function_value_with_helpers(body, &[0], None, Some(&helpers))
        });
        (value.is_some(), overflowed)
    };
    assert_eq!(
        overflowed("fn f(a: u8) -> u32 { if wide(a) + 300 > 5 { 1 } else { 0 } }"),
        (false, false)
    );
    assert_eq!(
        overflowed("fn f(a: u8) -> u32 { if a + 300 > 5 { 1 } else { 0 } }"),
        (false, true)
    );
    // Control: the helper call itself folds inside a comparison.
    assert_eq!(
        overflowed("fn f(a: u8) -> u32 { if wide(a) > 1 { 1 } else { 0 } }"),
        (true, false)
    );
}

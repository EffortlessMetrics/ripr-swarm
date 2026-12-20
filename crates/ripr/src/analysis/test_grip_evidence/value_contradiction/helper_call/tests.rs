#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::plain_header;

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

#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::unary_tail"))]
use super::*;

#[test]
fn pairs_only_one_prefix_operator_before_a_name() {
    assert_eq!(
        one_prefix_operator_apart("    -a", "    a"),
        Some((UnaryOperator::Neg, false))
    );
    assert_eq!(
        one_prefix_operator_apart("    a", "    !a"),
        Some((UnaryOperator::Not, true))
    );
    // A binary operator, a suffix, a digit operand or a wider edit is
    // not a prefix deletion on a name.
    for (old, new) in [
        ("    a-b", "    ab"),
        ("    a!", "    a"),
        ("    -1", "    1"),
        ("    -a", "    b"),
        ("    -ab", "    a"),
        ("    +a", "    a"),
    ] {
        assert_eq!(one_prefix_operator_apart(old, new), None, "{old} -> {new}");
    }
}

#[test]
fn reads_a_statement_free_one_line_parameter_tail() {
    let read = |text: &str, offset: usize| {
        OwnerTail::read(text, offset)
            .map(|tail| (tail.operator, tail.operand, tail.parameter_type, tail.tail))
    };
    assert_eq!(
        read("pub fn f(a: i32) -> i32 {\n    -a\n}", 1),
        Some((
            Some(UnaryOperator::Neg),
            "a".to_string(),
            "i32".to_string(),
            "-a".to_string()
        ))
    );
    assert_eq!(
        read("pub fn f(a: bool) -> bool {\n    a\n}", 1),
        Some((None, "a".to_string(), "bool".to_string(), "a".to_string()))
    );
    for (text, offset) in [
        // The tail is not on the probe's line.
        ("pub fn f(a: i32) -> i32 {\n    -a\n}", 0),
        // A statement before the tail (an early return, a shadow).
        (
            "pub fn f(a: i32) -> i32 {\n    if a == 5 { return 5; }\n    -a\n}",
            2,
        ),
        ("pub fn f(a: i32) -> i32 {\n    let a = 0;\n    -a\n}", 2),
        // A double prefix, a non-parameter name, a field, a method.
        ("pub fn f(a: i32) -> i32 {\n    --a\n}", 1),
        ("pub fn f(a: i32) -> i32 {\n    -B\n}", 1),
        ("pub fn f(p: P) -> i32 {\n    -p.x\n}", 1),
        ("pub fn f(&self) -> i32 {\n    -self\n}", 1),
        // An attribute in the body: an inner one on the block, an outer
        // one on the tail.
        (
            "pub fn f(a: i32) -> i32 {\n    #![cfg(any())]\n    -a\n}",
            2,
        ),
        ("pub fn f(a: i32) -> i32 {\n    #[cfg(any())]\n    -a\n}", 2),
        // A generic or async owner.
        ("pub fn f<T>(a: i32) -> i32 {\n    -a\n}", 1),
        ("pub async fn f(a: i32) -> i32 {\n    -a\n}", 1),
    ] {
        assert_eq!(read(text, offset), None, "{text}");
    }
}

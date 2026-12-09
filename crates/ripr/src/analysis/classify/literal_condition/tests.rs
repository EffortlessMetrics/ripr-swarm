#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::literal_condition"))]
use super::*;

fn read(text: &str, offset: usize) -> Option<(String, usize)> {
    IfCondition::read(text, offset, "f")
        .map(|read| (read.condition.syntax().text().to_string(), read.column))
}

#[test]
fn reads_the_one_if_condition_on_the_line() {
    assert_eq!(
        read(
            "pub fn f(x: i32) -> i32 {\n    if true { 1 } else { 2 }\n}",
            1
        ),
        Some(("true".to_string(), 7))
    );
    assert_eq!(
        read(
            "pub fn f(x: i32) -> i32 {\n    if x > 0 { 1 } else { 2 }\n}",
            1
        ),
        Some(("x > 0".to_string(), 7))
    );
    for (text, offset) in [
        // No `if` starts its condition on the line.
        (
            "pub fn f(x: i32) -> i32 {\n    if true { 1 } else { 2 }\n}",
            0,
        ),
        // Two conditions on one line, an attribute in the body, another
        // function's name.
        (
            "pub fn f(x: i32) -> i32 {\n    if true { 1 } else if x > 0 { 2 } else { 3 }\n}",
            1,
        ),
        (
            "pub fn f(x: i32) -> i32 {\n    #[cfg(any())]\n    if true { 1 } else { 2 }\n}",
            2,
        ),
        (
            "pub fn g(x: i32) -> i32 {\n    if true { 1 } else { 2 }\n}",
            1,
        ),
    ] {
        assert_eq!(read(text, offset), None, "{text}");
    }
}

#[test]
fn only_a_bare_bool_literal_is_forced() {
    let condition = |text: &str| {
        IfCondition::read(
            &format!("pub fn f(x: bool) -> i32 {{\n    if {text} {{ 1 }} else {{ 2 }}\n}}"),
            1,
            "f",
        )
        .and_then(|read| bool_literal(&read.condition))
    };
    assert_eq!(condition("true"), Some(true));
    assert_eq!(condition("false"), Some(false));
    for text in ["x", "!true", "(true)", "TRUE", "x == true"] {
        assert_eq!(condition(text), None, "{text}");
    }
}

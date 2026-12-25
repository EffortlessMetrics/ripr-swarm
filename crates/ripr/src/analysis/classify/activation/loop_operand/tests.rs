#![cfg(not(ripr_lib_test_skip = "analysis::classify::activation"))]
use super::*;

const INDENT: &str = "pub fn indent(s: &str, prefix: &str) -> String {\n    let mut result = String::new();\n    let trimmed = prefix.trim_end();\n    for (idx, line) in s.split_terminator('\\n').enumerate() {\n        if idx > 0 {\n            result.push('\\n');\n        }\n        if line.trim().is_empty() {\n            result.push_str(trimmed);\n        }\n    }\n    result\n}\n";

const PEEK: &str = "fn lowercase(s: &str) -> usize {\n    let mut chars = s.chars().peekable();\n    let mut n = 0;\n    while let Some(c) = chars.next() {\n        if c == 'x' && chars.peek().is_none() {\n            n += 1;\n        }\n    }\n    n\n}\n";

#[test]
fn a_for_pattern_name_is_loop_bound() {
    assert!(operand_is_loop_bound(INDENT, "idx"));
    assert!(operand_is_loop_bound(INDENT, "line.trim().is_empty()"));
    assert!(operand_is_loop_bound(INDENT, "!line.trim().is_empty()"));
}

#[test]
fn a_while_let_pattern_name_is_loop_bound() {
    assert!(operand_is_loop_bound(PEEK, "c"));
}

#[test]
fn a_name_bound_outside_a_loop_pattern_is_not_loop_bound() {
    assert!(!operand_is_loop_bound(INDENT, "trimmed"));
    assert!(!operand_is_loop_bound(INDENT, "result.len()"));
    assert!(!operand_is_loop_bound(INDENT, "prefix"));
    assert!(!operand_is_loop_bound(PEEK, "chars.peek().is_none()"));
    assert!(!operand_is_loop_bound(PEEK, "n"));
}

#[test]
fn a_path_call_literal_or_unparsed_owner_is_not_loop_bound() {
    assert!(!operand_is_loop_bound(INDENT, "idx::MAX"));
    assert!(!operand_is_loop_bound(INDENT, "line(3)"));
    assert!(!operand_is_loop_bound(INDENT, "0"));
    assert!(!operand_is_loop_bound(INDENT, ""));
    assert!(!operand_is_loop_bound("fn broken( {", "idx"));
}

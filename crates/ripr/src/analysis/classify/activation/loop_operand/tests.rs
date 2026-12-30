#![cfg(not(ripr_lib_test_skip = "analysis::classify::activation"))]
use super::*;

const INDENT: &str = "pub fn indent(s: &str, prefix: &str) -> String {\n    let mut result = String::new();\n    let trimmed = prefix.trim_end();\n    for (idx, line) in s.split_terminator('\\n').enumerate() {\n        if idx > 0 {\n            result.push('\\n');\n        }\n        if line.trim().is_empty() {\n            result.push_str(trimmed);\n        }\n    }\n    result\n}\n";

const PEEK: &str = "fn lowercase(s: &str) -> usize {\n    let mut chars = s.chars().peekable();\n    let mut n = 0;\n    while let Some(c) = chars.next() {\n        if c == 'x' && chars.peek().is_none() {\n            n += 1;\n        }\n    }\n    n\n}\n";

const ROOMY_AFTER_FOR: &str = "pub fn roomy(s: &str) -> bool {\n    let mut seen = 0;\n    for used in s.split(' ') {\n        seen += used.len();\n    }\n    let used = s.chars().filter(|c| c.is_alphabetic()).count() + seen;\n    if used > 3 {\n        return true;\n    }\n    false\n}\n";

const ROOMY_BEFORE_FOR: &str = "pub fn roomy(s: &str) -> bool {\n    let used = 1;\n    if used > 0 {\n        return false;\n    }\n    for used in s.split(' ') {\n        let _ = used.len();\n    }\n    true\n}\n";

const FOR_BODY: &str = "pub fn scan(s: &str) -> bool {\n    for used in s.split(' ') {\n        if used.len() > 3 {\n            return true;\n        }\n    }\n    false\n}\n";

const WHILE_LET_BODY: &str = "pub fn scan(s: &str) -> bool {\n    let mut parts = s.split(' ');\n    while let Some(used) = parts.next() {\n        if used.len() > 3 {\n            return true;\n        }\n    }\n    false\n}\n";

const WHILE_LET_CHAIN: &str = "pub fn scan(s: &str) -> bool {\n    let mut parts = s.split(' ');\n    while let Some(used) = parts.next() && used.len() > 3 {\n        return true;\n    }\n    false\n}\n";

const WHILE_LOCAL_AFTER: &str = "pub fn scan(s: &str) -> bool {\n    let used = 1;\n    while let Some(part) = s.split(' ').next() {\n        let _ = part;\n    }\n    if used > 0 {\n        return true;\n    }\n    false\n}\n";

const FOR_ITERABLE_USES_BINDING: &str = "pub fn scan(items: &[i32]) -> bool {\n    for x in items.iter().take_while(|_| x > 3) {\n        let _ = x;\n    }\n    false\n}\n";

#[test]
fn a_for_pattern_name_is_loop_bound_inside_the_loop_body() {
    assert!(operand_is_loop_bound(INDENT, "idx", 4));
    assert!(operand_is_loop_bound(INDENT, "line.trim().is_empty()", 7));
    assert!(operand_is_loop_bound(INDENT, "!line.trim().is_empty()", 7));
}

#[test]
fn a_while_let_pattern_name_is_loop_bound_inside_the_loop_body() {
    assert!(operand_is_loop_bound(PEEK, "c", 4));
}

#[test]
fn a_while_let_chain_condition_counts_as_loop_bound() {
    assert!(operand_is_loop_bound(WHILE_LET_CHAIN, "used", 2));
}

#[test]
fn a_plain_local_after_a_for_loop_with_the_same_name_is_not_loop_bound() {
    assert!(!operand_is_loop_bound(ROOMY_AFTER_FOR, "used", 6));
}

#[test]
fn a_plain_local_before_a_for_loop_with_the_same_name_is_not_loop_bound() {
    assert!(!operand_is_loop_bound(ROOMY_BEFORE_FOR, "used", 2));
}

#[test]
fn a_comparison_inside_the_for_loop_body_is_loop_bound() {
    assert!(operand_is_loop_bound(FOR_BODY, "used", 2));
}

#[test]
fn a_comparison_inside_a_while_let_loop_body_is_loop_bound() {
    assert!(operand_is_loop_bound(WHILE_LET_BODY, "used", 3));
}

#[test]
fn a_plain_local_outside_a_while_let_with_the_same_name_is_not_loop_bound() {
    assert!(!operand_is_loop_bound(WHILE_LOCAL_AFTER, "used", 6));
}

#[test]
fn a_comparison_in_the_for_iterable_expression_is_not_loop_bound() {
    assert!(!operand_is_loop_bound(FOR_ITERABLE_USES_BINDING, "x", 1));
}

#[test]
fn a_name_bound_outside_a_loop_pattern_is_not_loop_bound() {
    assert!(!operand_is_loop_bound(INDENT, "trimmed", 4));
    assert!(!operand_is_loop_bound(INDENT, "result.len()", 4));
    assert!(!operand_is_loop_bound(INDENT, "prefix", 4));
    assert!(!operand_is_loop_bound(PEEK, "chars.peek().is_none()", 4));
    assert!(!operand_is_loop_bound(PEEK, "n", 4));
}

#[test]
fn a_path_call_literal_or_unparsed_owner_is_not_loop_bound() {
    assert!(!operand_is_loop_bound(INDENT, "idx::MAX", 4));
    assert!(!operand_is_loop_bound(INDENT, "line(3)", 7));
    assert!(!operand_is_loop_bound(INDENT, "0", 4));
    assert!(!operand_is_loop_bound(INDENT, "", 4));
    assert!(!operand_is_loop_bound("fn broken( {", "idx", 0));
}

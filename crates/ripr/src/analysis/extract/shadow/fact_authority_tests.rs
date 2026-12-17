#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::*;
use crate::analysis::facts::LetBindingFact;

fn binding(line: usize, name: &str) -> LetBindingFact {
    LetBindingFact {
        line,
        scope_end: None,
        name: name.to_string(),
    }
}

#[test]
fn fact_fn_defeat_requires_exact_name_and_nonempty_callee() {
    let nested = ["try_parse_summary".to_string(), "score".to_string()];
    assert!(fact_body_defines_callee_fn(&nested, "try_parse_summary"));
    assert!(fact_body_defines_callee_fn(&nested, "score"));
    assert!(
        !fact_body_defines_callee_fn(&nested, "try_parse_summar"),
        "prefix callee is a different name"
    );
    assert!(
        !fact_body_defines_callee_fn(&nested, "try_parse_summary_result"),
        "the nested fn name is not a prefix-match callee"
    );
    assert!(
        !fact_body_defines_callee_fn(&nested, "expect_response"),
        "unrelated name never defeats"
    );
    assert!(
        !fact_body_defines_callee_fn(&nested, ""),
        "empty callee defeats nothing"
    );
    assert!(!fact_body_defines_callee_fn(&[], "score"));
}

#[test]
fn fact_let_shadow_is_first_matching_line_and_positional() {
    let bindings = vec![
        binding(0, "result"),
        binding(1, "try_parse_summary"),
        binding(1, "aux"),
        binding(4, "try_parse_summary"),
    ];
    assert_eq!(
        fact_body_let_shadow_line(&bindings, "try_parse_summary"),
        Some(1),
        "the FIRST matching binding line wins"
    );
    assert_eq!(fact_body_let_shadow_line(&bindings, "result"), Some(0));
    assert_eq!(fact_body_let_shadow_line(&bindings, "aux"), Some(1));
    assert_eq!(
        fact_body_let_shadow_line(&bindings, "expect_response"),
        None,
        "no matching binding means no shadow"
    );
    assert_eq!(
        fact_body_let_shadow_line(&bindings, ""),
        None,
        "empty callee never shadows"
    );
}

#[test]
fn fact_combined_defeat_follows_the_positional_rules() {
    let nested = ["expect_response".to_string()];
    let bindings = vec![binding(3, "try_parse_summary")];
    assert!(fact_body_shadows_callee_at_line(
        &nested,
        &bindings,
        "expect_response",
        0
    ));
    assert!(!fact_body_shadows_callee_at_line(
        &nested,
        &bindings,
        "try_parse_summary",
        2
    ));
    assert!(fact_body_shadows_callee_at_line(
        &nested,
        &bindings,
        "try_parse_summary",
        3
    ));
    assert!(fact_body_shadows_callee_at_line(
        &nested,
        &bindings,
        "try_parse_summary",
        9
    ));
}

#[test]
fn extract_pattern_words_matches_the_lexical_whole_word_class() {
    assert_eq!(
        extract_pattern_words("mut try_parse_summary"),
        vec!["mut".to_string(), "try_parse_summary".to_string()]
    );
    assert_eq!(
        extract_pattern_words("(a, x)"),
        vec!["a".to_string(), "x".to_string()]
    );
    assert_eq!(
        extract_pattern_words("Foo { x, y: z }"),
        vec![
            "Foo".to_string(),
            "x".to_string(),
            "y".to_string(),
            "z".to_string()
        ]
    );
    assert_eq!(extract_pattern_words("_"), vec!["_".to_string()]);
    assert_eq!(extract_pattern_words(""), Vec::<String>::new());
    // Every extracted word is a whole-word hit of the lexical
    // authority, and every whole-word hit is an extracted word.
    for (pattern, word) in [
        ("mut try_parse_summary", "try_parse_summary"),
        ("try_parse_summary_result", "try_parse_summary_result"),
        ("(a, x)", "x"),
        ("x1", "x1"),
    ] {
        assert!(
            extract_pattern_words(pattern)
                .iter()
                .any(|name| name == word),
            "`{word}` must tokenize out of `{pattern}`"
        );
    }
    for (pattern, word) in [
        ("try_parse_summary_result", "try_parse_summary"),
        ("x1", "x"),
        ("_x", "x"),
    ] {
        assert!(
            !extract_pattern_words(pattern)
                .iter()
                .any(|name| name == word),
            "`{word}` must NOT tokenize out of `{pattern}` (prefix/substring is another name)"
        );
    }
}

#[test]
fn scoped_shadow_ignores_a_genuine_call_in_the_last_match_arm() {
    let body = "match v {\n    Some(x) => helper(x),\n    _ => owner(1)\n}\n";
    assert!(
        !test_body_scoped_shadow_at_line(body, "owner"),
        "the last arm's body is not a pattern; a genuine owner(..) call must not shadow"
    );
}

#[test]
fn scoped_shadow_keeps_a_real_match_arm_binding() {
    let body = "match v {\n    Some(owner) => helper(x),\n    _ => other(1)\n}\n";
    assert!(
        test_body_scoped_shadow_at_line(body, "owner"),
        "a real arm binding of owner must still shadow"
    );
}

#[test]
fn scoped_shadow_table_covers_each_scanned_form() {
    let cases = [
        ("for pattern", "for owner in items { use_it(); }", true),
        ("for other", "for item in items { use_it(); }", false),
        (
            "if let pattern",
            "if let Some(owner) = value { use_it(); }",
            true,
        ),
        (
            "if let other",
            "if let Some(item) = value { use_it(); }",
            false,
        ),
        (
            "while let pattern",
            "while let Some(owner) = value { use_it(); }",
            true,
        ),
        (
            "while let other",
            "while let Some(item) = value { use_it(); }",
            false,
        ),
        ("closure parameter", "let f = |owner| owner;", true),
        ("closure other", "let f = |item| item;", false),
        ("nested fn parameter", "fn helper(owner: i32) { }", true),
        ("nested fn other", "fn helper(item: i32) { }", false),
        (
            "match arm binding",
            "match v { Some(owner) => helper(x), _ => other(1) }",
            true,
        ),
        (
            "match arm other",
            "match v { Some(item) => helper(x), _ => other(1) }",
            false,
        ),
        (
            "last arm bare call",
            "match v { Some(x) => helper(x), _ => owner(1) }",
            false,
        ),
        (
            "last arm block call",
            "match v { Some(x) => helper(x), _ => { owner(1) } }",
            false,
        ),
        (
            "last arm binding",
            "match v { Some(x) => helper(x), owner => owner(1) }",
            true,
        ),
        (
            "tuple pattern binding",
            "match pair { (owner, _) => owner(100, 100), _ => 0 }",
            true,
        ),
        (
            "struct pattern binding",
            "match pair { Foo { owner, .. } => owner(100, 100), _ => 0 }",
            true,
        ),
        (
            "nested tuple pattern binding",
            "match pair { Some((owner, _)) => owner(100, 100), _ => 0 }",
            true,
        ),
        (
            "slice pattern binding",
            "match pair { [owner, _] => owner(100, 100), _ => 0 }",
            true,
        ),
    ];
    for (label, body, expected) in cases {
        assert_eq!(
            test_body_scoped_shadow_at_line(body, "owner"),
            expected,
            "{label}: {body}"
        );
    }
}

#[test]
fn scoped_shadow_sees_a_loop_binding_with_newline_before_in() {
    assert!(test_body_scoped_shadow_at_line(
        "for owner\nin items { owner(1); }",
        "owner"
    ));
}

#[test]
fn scoped_shadow_sees_a_parameter_after_nested_parentheses() {
    assert!(test_body_scoped_shadow_at_line(
        "fn helper(pair: (u8, u8), owner: fn(i32, i32) -> i32) { owner(1, 2); }",
        "owner"
    ));
}

#[test]
fn scoped_shadow_sees_a_flat_tuple_pattern_binding() {
    assert!(test_body_scoped_shadow_at_line(
        "match pair { (owner, _) => owner(100, 100), _ => 0 }",
        "owner"
    ));
}

#[test]
fn scoped_shadow_sees_a_nested_tuple_pattern_binding() {
    assert!(test_body_scoped_shadow_at_line(
        "match pair { Some((owner, _)) => owner(100, 100), _ => 0 }",
        "owner"
    ));
}

#[test]
fn scoped_shadow_sees_a_slice_pattern_binding() {
    assert!(test_body_scoped_shadow_at_line(
        "match pair { [owner, _] => owner(100, 100), _ => 0 }",
        "owner"
    ));
}

#[test]
fn scoped_shadow_sees_a_binding_in_a_later_loop() {
    assert!(test_body_scoped_shadow_at_line(
        "for item in first { consume(item); } for owner in callbacks { owner(100, 100); }",
        "owner"
    ));
}

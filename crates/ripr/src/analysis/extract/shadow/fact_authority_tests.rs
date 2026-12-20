#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::*;
use crate::analysis::facts::LetBindingFact;

fn binding(line: usize, name: &str) -> LetBindingFact {
    LetBindingFact {
        line,
        name: name.to_string(),
        shadow_after_offset: 0,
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
fn fact_let_shadow_is_first_matching_offset_and_positional() {
    fn offset_binding(line: usize, name: &str, shadow_after_offset: u32) -> LetBindingFact {
        LetBindingFact {
            line,
            name: name.to_string(),
            shadow_after_offset,
        }
    }
    let bindings = vec![
        offset_binding(0, "result", 10),
        offset_binding(1, "try_parse_summary", 20),
        offset_binding(1, "aux", 25),
        offset_binding(4, "try_parse_summary", 40),
    ];
    assert_eq!(
        fact_body_let_shadow_line(&bindings, "try_parse_summary"),
        Some(20),
        "the earliest matching shadow offset wins"
    );
    assert_eq!(fact_body_let_shadow_line(&bindings, "result"), Some(10));
    assert_eq!(fact_body_let_shadow_line(&bindings, "aux"), Some(25));
    assert_eq!(
        fact_body_let_shadow_line(&[offset_binding(0, "absent", 0)], "absent"),
        None,
        "legacy zero-offset facts expose no shadow-after offset"
    );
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

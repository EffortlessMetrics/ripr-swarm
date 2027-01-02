#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::*;
use crate::analysis::facts::LetBindingFact;

fn binding(line: usize, name: &str) -> LetBindingFact {
    LetBindingFact {
        line,
        name: name.to_string(),
        shadow_after_offset: 0,
        scope_end: None,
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
            scope_end: None,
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

/// #19494: a completed `match` before a later arm must not pull `owner` from
/// between the two matches into the later arm's pattern.
#[test]
fn scoped_shadow_ignores_owner_call_between_two_match_blocks() {
    let body = "let a = 1u32;\nlet first = match a { 1 => 1, _ => 2 };\nassert_eq!(owner(100), 90);\nlet second = match first { 1 => 3, _ => 4 };";
    assert!(
        !test_body_scoped_shadow_at_line(body, "owner"),
        "owner between two match expressions must not be read as an arm binding"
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
fn scoped_shadow_ignores_block_arm_body_without_trailing_comma() {
    let body = "match n { 0 => { assert_eq!(owner(1), 2); } _ => {} }";
    assert!(
        !test_body_scoped_shadow_at_line(body, "owner"),
        "a prior block-bodied arm must not pollute a later wildcard pattern"
    );
}

#[test]
fn scoped_shadow_keeps_guard_binding_with_block_guard() {
    let body = "match v { Some(owner) if { ready() } => owner(1), _ => 0 }";
    assert!(
        test_body_scoped_shadow_at_line(body, "owner"),
        "bindings live in the pattern before `if`, not inside the guard block"
    );
}

#[test]
fn scoped_shadow_ignores_bitwise_or_chained_calls() {
    let body = "assert_eq!(1 | owner(100) | 4, 7);";
    assert!(
        !test_body_scoped_shadow_at_line(body, "owner"),
        "bitwise `|` must not pair as a closure parameter list"
    );
}

#[test]
fn scoped_shadow_sees_closure_after_bitwise_or_expression() {
    let body = "let flags = a | b; let run = |owner| owner(1);";
    assert!(
        test_body_scoped_shadow_at_line(body, "owner"),
        "a real closure after a statement boundary must still shadow"
    );
}

#[test]
fn scoped_shadow_ignores_fn_suffix_in_identifier_before_later_call() {
    let body = "let run_fn = 1;\nassert_eq!(owner(1), 2);\n";
    assert!(
        !test_body_scoped_shadow_at_line(body, "owner"),
        "a trailing `fn` inside an identifier must not pair with a later call paren list"
    );
}

#[test]
fn scoped_shadow_sees_if_let_struct_pattern_binding() {
    let body = "if let Point { owner, .. } = p { owner(1); }";
    assert!(
        test_body_scoped_shadow_at_line(body, "owner"),
        "struct patterns in if let must still shadow the callee name"
    );
}

#[test]
fn scoped_shadow_for_loop_with_utf8_pattern_does_not_panic() {
    assert!(
        !test_body_scoped_shadow_at_line("for café in items { use_item(); }", "owner"),
        "non-ASCII in the for-loop pattern must not panic during separator scanning"
    );
}

#[test]
fn scoped_shadow_ignores_owner_between_impl_for_and_for_loop() {
    let body = "impl Trait for Mock {}\nassert_eq!(owner(100), 90);\nfor item in items {}";
    assert!(
        !test_body_scoped_shadow_at_line(body, "owner"),
        "`impl Trait for` must not pair with a later `for` loop's `in`"
    );
}

#[test]
fn scoped_shadow_sees_compact_if_let_binding_without_spaces_around_equals() {
    let body = "if let Some(owner)=value { owner(1); }";
    assert!(
        test_body_scoped_shadow_at_line(body, "owner"),
        "compact `if let` must still read the pattern before a lone `=`"
    );
}

#[test]
fn scoped_shadow_sees_nested_delimiters_inside_match_arm_patterns() {
    assert!(test_body_scoped_shadow_at_line(
        "match pair { Some((owner, _)) => owner(100, 100), _ => 0 }",
        "owner"
    ));
    assert!(test_body_scoped_shadow_at_line(
        "match pair { [owner, _] => owner(100, 100), _ => 0 }",
        "owner"
    ));
}

#[test]
fn lexical_fallback_two_match_shape_does_not_shadow_owner_for_direct_credit() {
    use crate::analysis::classify::test_shadows_owner;
    use crate::analysis::facts::{CallFact, SharedFactSlice, TestSummary};
    use std::path::PathBuf;

    let body = "let a = 1u32;\nlet first = match a { 1 => 1, _ => 2 };\nassert_eq!(kb(100), 100000);\nlet second = match first { 1 => 3, _ => 4 };";
    let test = TestSummary {
        name: "boundary".to_string(),
        file: PathBuf::from("tests/lexical_fallback.rs"),
        start_line: 1,
        end_line: 6,
        body: body.to_string().into(),
        calls: vec![CallFact {
            line: 3,
            name: "kb".to_string(),
            text: "assert_eq!(kb(100), 100000);".into(),
        }]
        .into(),
        assertions: Vec::new(),
        attrs: SharedFactSlice::empty(),
        literals: SharedFactSlice::empty(),
        nested_fn_names: SharedFactSlice::empty(),
        let_bindings: SharedFactSlice::empty(),
        generated: None,
    };
    assert!(
        !test_shadows_owner(&test, "kb"),
        "lexical fallback must not treat owner between match blocks as bound"
    );

    let shadowed = TestSummary {
        body: "match v { Some(kb) => x, _ => 0 }\nassert_eq!(kb(1), 1000);"
            .to_string()
            .into(),
        ..test
    };
    assert!(
        test_shadows_owner(&shadowed, "kb"),
        "negative control: a real match-arm binding must still shadow the whole body"
    );
}

#[test]
fn an_unrecovered_call_offset_fails_closed_on_the_bindings_own_line() {
    // #20192: `{ let owner = |..| 7; owner(1) }` on one line. Without the
    // call's offset the line alone cannot tell the initializer from a call
    // after the `;`, so the binding's own line reads as shadowed.
    let bindings = vec![LetBindingFact {
        line: 4,
        name: "owner".to_string(),
        shadow_after_offset: 40,
        scope_end: None,
    }];
    assert!(!fact_body_shadows_callee_at_line(
        &[],
        &bindings,
        "owner",
        3
    ));
    assert!(fact_body_shadows_callee_at_line(&[], &bindings, "owner", 4));
    assert!(fact_body_shadows_callee_at_line(&[], &bindings, "owner", 5));
}

#[test]
fn the_body_tells_an_initializer_from_a_call_after_the_let_on_one_line() {
    // #20199 beside #20192: on the binding's own line only the body says
    // which side of the `;` a call is on.
    let shadowed = |line: &str| {
        let body = format!("fn t() {{\n    {line}\n}}");
        let after = body.find(';').map_or(0, |at| at + 1);
        let bindings = [LetBindingFact {
            line: 1,
            name: "owner".to_string(),
            shadow_after_offset: u32::try_from(after).unwrap_or(0),
            scope_end: None,
        }];
        ShadowAuthority::ParserBodyFacts {
            nested_fn_names: &[],
            let_bindings: &bindings,
        }
        .body_shadows_callee_on_line_of(&body, "owner", 1)
    };
    for live in [
        "let owner = owner(1);",
        "let owner = owner(1); assert_eq!(owner, 1);",
        "let owner: i32 = i32::from(owner(1)); // owner(2)",
        "assert_eq!((owner(1), { let owner = 1; owner }), (1, 1));",
    ] {
        assert!(!shadowed(live), "{live}");
    }
    for hidden in [
        "assert_eq!({ let owner = |_| 7; owner(1) }, 7);",
        "let owner = owner(1); owner (2)",
        "let owner = \"owner(1)\"; owner::<u8>(2)",
        "let owner = 1;",
        "assert_eq!({ if let owner = f { owner(1) } else { 0 } }, 7);",
    ] {
        assert!(shadowed(hidden), "{hidden}");
    }
}

#[test]
fn a_call_with_more_code_after_it_on_its_line_recovers_its_offset() {
    // #20192: the captured call text is only `owner(100, 100)`, while the
    // line goes on with `}, 777);`.
    let body = "{\n    assert_eq!({ let owner = |_: i32, _: i32| 777; owner(100, 100) }, 777);\n}";
    let at = direct_call_start_offset_in_body(body, 1, "owner", "owner(100, 100)");
    assert_eq!(at, body.find("owner(100"));
    // The whole rest of the line as call text still matches, as before.
    let rest = "owner(100, 100) }, 777);";
    assert_eq!(
        direct_call_start_offset_in_body(body, 1, "owner", rest),
        body.find("owner(100")
    );
    // A call text that matches neither way is not recovered.
    assert_eq!(
        direct_call_start_offset_in_body(body, 1, "owner", "owner(5, 5)"),
        None
    );
}

#[test]
fn a_let_that_ends_on_the_call_line_defeats_a_call_known_only_by_line() {
    let body = "fn probe() {\n    let score = |a| a; score(1);\n    score(2);\n}";
    let after = body.find("; score").map_or(0, |at| at + 1);
    let bindings = [LetBindingFact {
        line: 1,
        name: "score".to_string(),
        shadow_after_offset: u32::try_from(after).unwrap_or(0),
        scope_end: None,
    }];
    let parsed = ShadowAuthority::ParserBodyFacts {
        nested_fn_names: &[],
        let_bindings: &bindings,
    };
    for authority in [parsed, ShadowAuthority::LexicalMaskedBody] {
        assert!(!authority.body_may_shadow_callee_on_line(body, "score", 0));
        assert!(authority.body_may_shadow_callee_on_line(body, "score", 1));
        assert!(authority.body_may_shadow_callee_on_line(body, "score", 2));
        assert!(!authority.body_may_shadow_callee_on_line(body, "other", 1));
    }
}

fn parsed_test(source: &str) -> Result<crate::analysis::facts::TestSummary, String> {
    crate::analysis::rust_index::summarize_file("tests/t.rs".into(), source.to_string())
        .tests
        .into_iter()
        .next()
        .ok_or_else(|| format!("no test in:\n{source}"))
}

#[test]
fn a_local_binding_does_not_shadow_a_path_qualified_call() -> Result<(), String> {
    for path in ["demo::step", "crate::step", "super::step", "::demo::step"] {
        for body in [
            "let step = |x| x;\n step(1);\n assert_eq!(PATH(10), 11);",
            "for step in all() {\n step(1);\n assert_eq!(PATH(10), 11);\n }",
            "let run = |step: F| {\n step(1);\n assert_eq!(PATH(10), 11);\n };",
        ] {
            let source = format!("#[test]\nfn t() {{\n {}\n}}\n", body.replace("PATH", path));
            let test = parsed_test(&source)?;
            let line_of = |needle: &str| {
                test.body
                    .find(needle)
                    .map(|at| test.body[..at].matches('\n').count())
                    .ok_or_else(|| format!("no `{needle}` in:\n{source}"))
            };
            let qualified = line_of(path)?;
            let bare = line_of("step(1)")?;
            let parsed = ShadowAuthority::ParserBodyFacts {
                nested_fn_names: &test.nested_fn_names,
                let_bindings: &test.let_bindings,
            };
            let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
            assert_eq!(
                direct_call_start_offset_in_body(&test.body, qualified, "step", "step(10)"),
                None,
                "a qualified call is judged by its line: {source}"
            );
            for authority in [parsed, ShadowAuthority::LexicalMaskedBody] {
                for (line, shadowed) in [(qualified, false), (bare, true)] {
                    assert_eq!(
                        authority.body_shadows_callee_on_line_of(&test.body, "step", line),
                        shadowed,
                        "{source}"
                    );
                    assert_eq!(
                        authority.body_shadows_callee_at_line(&masked, "step", line),
                        shadowed,
                        "{source}"
                    );
                    assert_eq!(
                        authority.body_may_shadow_callee_on_line(&masked, "step", line),
                        shadowed,
                        "{source}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn a_qualified_call_stays_judged_beside_a_bare_call_or_a_local_fn() {
    for body in [
        "for step in all() {\n step(demo::step(1));\n }",
        "for step in all() {\n step::<u8>(1); demo::step(1);\n }",
        "mod demo { pub fn step(_: i32) {} }\n demo::step(1);",
    ] {
        let body = format!("fn t() {{\n {body}\n}}");
        assert!(
            ShadowAuthority::LexicalMaskedBody.body_shadows_callee_on_line_of(&body, "step", 2),
            "{body}"
        );
    }
}

#[test]
fn a_scoped_binding_hides_a_name_only_while_no_call_leaves_its_scope() -> Result<(), String> {
    // (body, every call is the local's, an assertion may be the local's)
    for (body, every, asserted) in [
        (
            "let _ = v.map(|helper| helper(1));\n let got = helper();\n assert_eq!(got, 1);",
            false,
            false,
        ),
        (
            "assert!(v.all(|helper| helper(1) == 1));\n assert_eq!(helper(), 1);",
            false,
            true,
        ),
        (
            "for helper in v {\n assert_eq!(helper(), 1);\n }\n let _ = helper();",
            false,
            true,
        ),
        (
            "for helper in v {\n let got = helper();\n assert!(got);\n }\n let _ = helper();",
            false,
            true,
        ),
        (
            "let got = v.map(|helper| helper(1)).count() > 0; assert!(got);\n let _ = helper();",
            false,
            true,
        ),
        (
            "for helper in v {\n assert_eq!(helper(), 1);\n }",
            true,
            true,
        ),
        (
            "let _ = v.map(|helper| helper(1));\n assert_eq!(demo::helper(), 1);",
            true,
            true,
        ),
        ("let helper = f();\n assert_eq!(helper(), 1);", true, true),
        ("assert_eq!(helper(), 1);", false, false),
    ] {
        let source =
            format!("#[doc = \"an attribute ahead of the fn\"]\n#[test]\nfn t() {{\n {body}\n}}\n");
        let test = parsed_test(&source)?;
        assert_eq!(
            (
                test_binds_every_call(&test, "helper"),
                test_binds_an_asserted_or_every_call(&test, "helper"),
            ),
            (every, asserted),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn a_let_after_an_ended_scope_still_reads_its_initializer_as_the_outer_call() -> Result<(), String>
{
    let test = parsed_test(
        "#[test]\nfn t() {\n let _ = v.map(|owner| owner(1));\n let owner = owner(2);\n}\n",
    )?;
    let line = test
        .body
        .find("owner(2)")
        .map(|at| test.body[..at].matches('\n').count())
        .ok_or("no initializer call")?;
    let parsed = ShadowAuthority::ParserBodyFacts {
        nested_fn_names: &test.nested_fn_names,
        let_bindings: &test.let_bindings,
    };
    assert!(!parsed.body_shadows_callee_on_line_of(&test.body, "owner", line));
    Ok(())
}

#[test]
fn a_binding_in_a_test_attribute_is_left_out_and_does_not_underflow() -> Result<(), String> {
    // A closure inside a macro in an attribute on the `fn` line starts before
    // the body, where offsets begin.
    let test = parsed_test(
        "macro_rules! m { ($e:expr) => { \"d\" } }\n#[test] #[doc = m!(|score| score(1))] fn check() { assert_eq!(score(10), 11); }\n",
    )?;
    assert!(
        test.let_bindings
            .iter()
            .all(|binding| binding.name != "score"),
        "{:?}",
        test.let_bindings
    );
    Ok(())
}

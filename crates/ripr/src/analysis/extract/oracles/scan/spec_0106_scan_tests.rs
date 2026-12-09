#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::*;
use crate::domain::OracleKind;

#[test]
fn line_scanner_collects_multiline_exact_fallible_oracle() -> Result<(), String> {
    let facts = extract_line_scanned_oracles(
        r#"
                ensure!(
                    state == TerminalState::Pass,
                    "terminal state must match"
                );
            "#,
        10,
    );
    let fact = facts
        .first()
        .ok_or_else(|| "expected multiline ensure oracle".to_string())?;
    if facts.len() != 1
        || fact.kind != OracleKind::ExactValue
        || fact.strength != crate::domain::OracleStrength::Strong
    {
        return Err(format!("unexpected multiline ensure oracle: {facts:?}"));
    }
    Ok(())
}

#[test]
fn line_scanner_does_not_consume_expect_named_function_body() -> Result<(), String> {
    let facts = extract_line_scanned_oracles(
        r#"fn expect_metric_recorded() {
    ensure!(
        state == TerminalState::Pass,
        "terminal state must match"
    );
}"#,
        10,
    );
    let fact = facts
        .first()
        .ok_or_else(|| "expected nested ensure oracle".to_string())?;
    if facts.len() != 1
        || fact.line != 11
        || fact.kind != OracleKind::ExactValue
        || fact.strength != crate::domain::OracleStrength::Strong
        || fact.text.contains("fn expect_metric_recorded")
    {
        return Err(format!("unexpected expect-named scan result: {facts:?}"));
    }
    Ok(())
}

// Control 1 (POSITIVE): unwrap_err_bound_variables collects the variable name.
#[test]
fn unwrap_err_binding_recognized_and_variable_collected() {
    let body = r"
            let err = compute(-1).unwrap_err();
            assert_eq!(err, CalcError::Negative);
        ";
    let vars = unwrap_err_bound_variables(body);
    assert!(
        vars.contains("err"),
        "bound variable 'err' must be collected from unwrap_err() binding"
    );
}

#[test]
fn unwrap_err_binding_survives_a_semicolon_inside_an_array_argument() {
    // #14810 round 3: the statement split is depth-aware, so the `;` in
    // `&[1; 3]` does not cut the binding in half.
    let body = r"
            let err = compute(&[1; 3]).unwrap_err();
            assert_eq!(err, CalcError::Negative);
        ";
    let vars = unwrap_err_bound_variables(body);
    assert!(
        vars.contains("err"),
        "a `;` inside an array argument must not hide the unwrap_err binding: {vars:?}"
    );
}

#[test]
fn unwrap_err_binding_survives_brackets_in_strings_and_comments() {
    for receiver in [
        r#"parse("(")"#,
        r#"parse(")")"#,
        r#"parse("{")"#,
        r#"parse("}")"#,
        r#"parse("x") /* ( */ "#,
        r#"parse("x")"#,
    ] {
        let body = format!("let err = {receiver}.unwrap_err(); assert_eq!(err, E::Unclosed);");
        let vars = unwrap_err_bound_variables(&body);
        assert!(
            vars.contains("err"),
            "expected an unwrap_err binding for {receiver}: {vars:?}"
        );
    }
}

#[test]
fn unwrap_err_binding_distinguishes_square_brackets_in_strings_from_syntax() {
    for (quoted, bare) in [(r#""[""#, "["), (r#""]""#, "]")] {
        let body =
            |arg| format!("let err = parse({arg}).unwrap_err(); assert_eq!(err, E::Unclosed);");
        let quoted_vars = unwrap_err_bound_variables(&body(quoted));
        assert!(
            quoted_vars.contains("err"),
            "a square bracket in the string argument {quoted} must preserve the binding: {quoted_vars:?}"
        );

        let bare_vars = unwrap_err_bound_variables(&body(bare));
        assert!(
            bare_vars.is_empty(),
            "unmatched square bracket syntax {bare} must leave the binding unrecognized: {bare_vars:?}"
        );
    }
}

#[test]
fn extract_assertions_keeps_the_discriminator_after_a_bracket_in_a_string() {
    // End-to-end shape of the same defect: the unit test above pins the
    // collected name, this pins what the consumer does with it. Without the
    // binding the assertion is still reported, but as a plain value instead
    // of an error-variant oracle, so the seam claims a missing
    // discriminator it has.
    let body = r#"
            let err = parse("(").unwrap_err();
            assert_eq!(err, E::Unclosed);
        "#;
    let facts = extract_assertions(body, 1);
    let actual: Vec<_> = facts
        .iter()
        .map(|fact| (fact.line, fact.text.as_str(), &fact.kind))
        .collect();
    assert_eq!(
        actual,
        [(
            3,
            "assert_eq!(err, E::Unclosed);",
            &OracleKind::ExactErrorVariant
        )]
    );
}

#[test]
fn unwrap_err_binding_survives_an_unbalanced_angle_in_a_comment() {
    // #14810 round 3: the comment's `<` must not leave the angle depth
    // open and hide the binding `=`.
    let body = r"
            let err: MyErr /* Array<T */ = compute(-1).unwrap_err();
            assert_eq!(err, CalcError::Negative);
        ";
    let vars = unwrap_err_bound_variables(body);
    assert!(
        vars.contains("err"),
        "an unbalanced `<` in a comment must not hide the unwrap_err binding: {vars:?}"
    );
}

#[test]
fn expect_err_binding_also_recognized() {
    let body = r#"
            let err = compute(-1).expect_err("should fail");
            assert_eq!(err, CalcError::Negative);
        "#;
    let vars = unwrap_err_bound_variables(body);
    assert!(
        vars.contains("err"),
        "bound variable from expect_err() must also be collected"
    );
}

// Control 1 end-to-end: extract_assertions upgrades the oracle kind to ExactErrorVariant.
#[test]
fn multiline_expect_comparison_is_joined_before_classification() {
    let facts = extract_assertions("expect![[\"x\"]].assert_eq(\n    &render(4));", 1);
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].kind, OracleKind::Snapshot);
    assert_eq!(facts[0].strength, OracleStrength::Medium);
}

#[test]
fn expect_comparisons_are_read_in_their_lexical_context() {
    for body in [
        "/*\nexpect![\"x\"].assert_eq(&render(4));\n*/",
        "let note = r#\"\nexpect![\"x\"].assert_eq(&render(4));\n\"#;",
    ] {
        let facts = extract_assertions(body, 1);
        assert!(
            facts.iter().all(|fact| fact.kind != OracleKind::Snapshot),
            "{body}: {facts:?}"
        );
    }
    for body in [
        "expect![\"x\"]\n    .assert_eq(&render(4));",
        "expect![[\"x\"]].assert_eq(&render(4).replace(\"w\", \"v\"));",
    ] {
        let facts = extract_assertions(body, 1);
        assert_eq!(facts.len(), 1, "{body}: {facts:?}");
        assert_eq!(facts[0].kind, OracleKind::Snapshot, "{body}");
        assert_eq!(facts[0].strength, OracleStrength::Medium, "{body}");
    }
}

fn assert_no_snapshot(body: &str) {
    let facts = extract_assertions(body, 1);
    assert!(
        facts.iter().all(|fact| fact.kind != OracleKind::Snapshot),
        "{body}: {facts:?}"
    );
}

fn assert_one_medium_snapshot(body: &str) {
    let facts = extract_assertions(body, 1);
    assert_eq!(facts.len(), 1, "{body}: {facts:?}");
    assert_eq!(facts[0].kind, OracleKind::Snapshot, "{body}");
    assert_eq!(facts[0].strength, OracleStrength::Medium, "{body}");
}

#[test]
fn expect_fallback_method_spelling_in_literal_keeps_wrapped_comparison() {
    assert_one_medium_snapshot(
        r#"expect!["text .assert_eq("]
    .assert_eq(&render(4));"#,
    );
}

#[test]
fn expect_fallback_raw_quote_keeps_following_assertion_separate() {
    let body = r##"expect![[r#"""#]]
    .assert_eq(&render(4));
assert_eq!(other(), 2);"##;
    let facts = extract_assertions(body, 10);
    assert_eq!(facts.len(), 2, "{facts:?}");
    assert_eq!(
        (facts[0].line, &facts[0].kind, &facts[0].strength),
        (10, &OracleKind::Snapshot, &OracleStrength::Medium)
    );
    assert_eq!(
        facts[0].text,
        r##"expect![[r#"""#]]
.assert_eq(&render(4));"##
    );
    assert_eq!(
        (
            facts[1].line,
            facts[1].text.as_str(),
            &facts[1].kind,
            &facts[1].strength
        ),
        (
            12,
            "assert_eq!(other(), 2);",
            &OracleKind::ExactValue,
            &OracleStrength::Strong
        )
    );
}

#[test]
fn expect_fallback_keeps_snapshot_before_same_row_error_observer() {
    let body = r#"    expect![["x"]].assert_eq(&render(4)); fallible().unwrap_err();"#;
    let facts = extract_assertions(body, 7);
    assert_eq!(facts.len(), 2, "{facts:?}");
    assert_eq!(
        (
            facts[0].line,
            facts[0].text.as_str(),
            &facts[0].kind,
            &facts[0].strength
        ),
        (
            7,
            r#"expect![["x"]].assert_eq(&render(4));"#,
            &OracleKind::Snapshot,
            &OracleStrength::Medium
        )
    );
    assert_eq!(
        (
            facts[1].line,
            facts[1].text.as_str(),
            &facts[1].kind,
            &facts[1].strength
        ),
        (
            7,
            "fallible().unwrap_err()",
            &OracleKind::BroadError,
            &OracleStrength::Weak
        )
    );
}

#[test]
fn expect_fallback_maps_the_receiver_when_text_survives_after_the_error_observer() {
    let comparison = r#"expect![["x"]].assert_eq(&render(4));"#;
    for tail in ["// trailing", "let marker = 2;"] {
        let facts = extract_assertions(&format!("{comparison} fallible().unwrap_err(); {tail}"), 7);
        assert_eq!(facts.len(), 2, "{facts:?}");
        assert_eq!(facts[0].text, format!("{comparison} {tail}"));
        assert_eq!(facts[0].line, 7);
        assert_eq!(facts[0].kind, OracleKind::Snapshot);
        assert_eq!(facts[0].strength, OracleStrength::Medium);
        assert_eq!(facts[1].kind, OracleKind::BroadError);
    }
}

#[test]
fn expect_fallback_arbitrary_receiver_with_expect_argument_gets_no_snapshot() {
    let body = r#"other.assert_eq(&expect!["text .assert_eq("]); fallible().unwrap_err();"#;
    let facts = extract_assertions(body, 1);
    assert_eq!(facts.len(), 2, "{facts:?}");
    assert_eq!(facts[0].text, "fallible().unwrap_err()");
    assert_eq!(facts[0].kind, OracleKind::BroadError);
    assert_eq!(
        facts[1].text,
        r#"other.assert_eq(&expect!["text .assert_eq("]);"#
    );
    assert_eq!(facts[1].kind, OracleKind::Unknown);
    assert_eq!(facts[1].strength, OracleStrength::Unknown);
}

#[test]
fn expect_comparisons_in_a_closure_body_opened_earlier_are_not_snapshot_oracles() {
    for body in [
        "let check = || {\nexpect![\"x\"].assert_eq(&render(4));\n};\nlet _ = check;",
        "let check = move |x: u32| {\n    expect![[\"x\"]].assert_eq(&render(x));\n};\nlet _ = check;",
        "let check = |x: u32| -> () {\nexpect![\"x\"]\n    .assert_eq(&render(x));\n};\nlet _ = check;",
        "let check = ||\n    expect![\"x\"].assert_eq(&render(4));\nlet _ = check;",
    ] {
        assert_no_snapshot(body);
    }
    // A closure that has already closed leaves the next row in plain code.
    assert_one_medium_snapshot(
        "let check = || { 1 };\nexpect![\"x\"].assert_eq(&render(check()));",
    );
}

#[test]
fn expect_comparisons_on_a_row_closing_a_block_comment_read_its_live_part() {
    assert_no_snapshot("/*\nexpect![\"x\"].assert_eq(&render(4)); // */ let marker = 0;");
    assert_one_medium_snapshot("/* the old snapshot\n*/ expect![\"x\"].assert_eq(&render(4));");
    // Live code after the closing comment keeps its own admission.
    let facts = extract_assertions(
        "/*\nexpect![\"x\"].assert_eq(&render(4)); */ assert_eq!(render(4), \"w12\");",
        1,
    );
    assert_eq!(facts.len(), 1, "{facts:?}");
    assert_eq!(facts[0].text, "assert_eq!(render(4), \"w12\");");
    assert_ne!(facts[0].kind, OracleKind::Snapshot);
}

#[test]
fn expect_comparison_complete_after_its_receiver_rows_is_committed() {
    for body in [
        "expect![[\n    \"x\"\n]].assert_eq(&render(4));",
        "expect![[\n    \"x\"\n]].assert_eq(&render(4));\nlet after = 1;",
    ] {
        assert_one_medium_snapshot(body);
    }
}

#[test]
fn unrelated_or_unrun_comparisons_are_not_snapshot_oracles() {
    for body in [
        r#"expect!["x"]; other.assert_eq(&render(4));"#,
        r#"let unused = || expect!["x"].assert_eq(&render(4));"#,
    ] {
        let facts = extract_assertions(body, 1);
        assert!(
            facts.iter().all(|fact| fact.kind != OracleKind::Snapshot),
            "{body}: {facts:?}"
        );
    }
}

#[test]
fn extract_assertions_upgrades_unwrap_err_variant_to_exact_error_variant() {
    let body = r"
            let err = compute(-1).unwrap_err();
            assert_eq!(err, CalcError::Negative);
        ";
    let facts = extract_assertions(body, 1);
    let got = facts.iter().find(|f| f.text.contains("assert_eq!"));
    assert!(got.is_some(), "must find the assert_eq! fact");
    assert_eq!(
        got.map(|f| f.kind.clone()),
        Some(OracleKind::ExactErrorVariant),
        "assert_eq!(err, CalcError::Negative) on unwrap_err binding must be ExactErrorVariant"
    );
}

#[test]
fn extract_assertions_upgrades_inline_unwrap_err_variant_to_exact_error_variant() {
    let body = r"
            assert_eq!(compute(-1).unwrap_err(), CalcError::Negative);
        ";
    let facts = extract_assertions(body, 1);
    let got = facts.iter().find(|f| f.text.contains("assert_eq!"));
    assert!(got.is_some(), "must find the inline assert_eq! fact");
    assert_eq!(
        got.map(|f| f.kind.clone()),
        Some(OracleKind::ExactErrorVariant),
        "inline unwrap_err variant equality must be ExactErrorVariant"
    );
}

#[test]
fn extract_assertions_inline_non_variant_unwrap_err_stays_exact_value() -> Result<(), String> {
    let body = r"
            assert_eq!(compute(-1).unwrap_err(), err);
        ";
    let facts = extract_assertions(body, 1);
    let got = facts
        .iter()
        .find(|f| f.text.contains("assert_eq!"))
        .ok_or_else(|| "must find the inline assert_eq! fact".to_string())?;
    if got.kind != OracleKind::ExactValue {
        return Err(format!(
            "inline unwrap_err compared with a non-variant must stay ExactValue, got {:?}",
            got.kind
        ));
    }
    if got.strength != crate::domain::OracleStrength::Strong {
        return Err("non-variant inline control stays strong ExactValue".to_string());
    }
    Ok(())
}

#[test]
fn extract_assertions_upgrades_expect_err_constructor_payload_equality_to_exact_error_variant()
-> Result<(), String> {
    let body = r#"
            let duplicate_id = "duplicate";
            let err = validate(duplicate_id)
                .expect_err("duplicate should fail");
            assert_eq!(
                err,
                CargoAllowError::new(format!("duplicate allow id `{}`", duplicate_id))
            );
        "#;
    let facts = extract_assertions(body, 1);
    let got = facts
        .iter()
        .find(|fact| fact.text.contains("CargoAllowError::new"))
        .ok_or_else(|| "must find constructor-payload equality assertion".to_string())?;
    if got.kind != OracleKind::ExactErrorVariant {
        return Err(format!(
            "constructor-payload equality on expect_err binding must be ExactErrorVariant, got {:?}",
            got.kind
        ));
    }
    Ok(())
}

#[test]
fn extract_assertions_does_not_collect_after_line_comment_delimiter() -> Result<(), String> {
    let body = r#"
            assert!(first_observed); // (
            assert!(second_observed);
        "#;
    let facts = extract_assertions(body, 1);
    if facts.len() != 2 {
        return Err(format!(
            "line comment delimiter should not join assertions: {facts:?}"
        ));
    }
    if facts[0].text.contains("second_observed") {
        return Err(format!(
            "first assertion should not consume the second assertion: {:?}",
            facts[0]
        ));
    }
    Ok(())
}

// Formatting robustness: a single-line test body (`let` not at the start of
// a source line, sitting mid-line after `{`) must still expose the binding.
// Without statement-wise splitting the binding is hidden, the assertion is
// never upgraded, and a discriminated error_path seam carries a
// contradictory `missing_discriminators` line.
#[test]
fn unwrap_err_binding_detected_in_single_line_body() {
    let body =
        "fn t() { let err = compute(-1).unwrap_err(); assert_eq!(err, CalcError::Negative); }";
    let vars = unwrap_err_bound_variables(body);
    assert!(
        vars.contains("err"),
        "binding in a single-line body must be collected, not only `let`-at-line-start"
    );
}

// End-to-end (lexical path): a brace-prefixed binding (`let` sharing the
// opening line of the fn body) is now detected, so the own-line assertion
// upgrades to ExactErrorVariant. Isolates the binding-detection fix from the
// separate line-classifier `{`-confusion that a fully single-line body trips.
#[test]
fn extract_assertions_upgrades_brace_prefixed_unwrap_err_variant() {
    let body = "fn t() { let err = compute(-1).unwrap_err();\n            assert_eq!(err, CalcError::Negative);\n}";
    let facts = extract_assertions(body, 1);
    let got = facts.iter().find(|f| f.text.contains("assert_eq!"));
    assert_eq!(
        got.map(|f| f.kind.clone()),
        Some(OracleKind::ExactErrorVariant),
        "brace-prefixed unwrap_err variant assertion must upgrade to ExactErrorVariant"
    );
}

#[test]
fn multiple_bindings_separated_by_braces_all_collected() {
    let body = "fn t() { if c { let a = f().unwrap_err(); } let b = g().expect_err(\"x\"); }";
    let vars = unwrap_err_bound_variables(body);
    assert!(vars.contains("a") && vars.contains("b"), "got {vars:?}");
}

// Control 3 (GENERIC): generic assertion stays at its original classification.
#[test]
fn generic_assertion_on_unwrap_err_var_not_upgraded() {
    let body = r#"
            let err = compute(-1).unwrap_err();
            assert!(err.to_string().contains("error"));
        "#;
    let facts = extract_assertions(body, 1);
    let got = facts.iter().find(|f| f.text.contains("assert!"));
    assert!(got.is_some(), "must find the assert! fact");
    assert_ne!(
        got.map(|f| f.kind.clone()),
        Some(OracleKind::ExactErrorVariant),
        "generic assertion without variant token must not be upgraded to ExactErrorVariant"
    );
}

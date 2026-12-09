#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::*;
use crate::domain::{OracleKind, OracleStrength};

/// The `ripr agent stub --write` template: the expected value is still a
/// `todo!()`, so the assertion cannot fail for a wrong result (#14810).
const STUB_BODY: &str = r#"
fn price_boundary_discriminator() {
    use super::*;
    let amount: u32 = 100;
    let threshold: u32 = 100;
    let expected: u32 = todo!("ripr: write the value `price` should return");
    assert_eq!(price(amount, threshold), expected);
}
"#;

fn only_fact(body: &str) -> Result<OracleFact, String> {
    let facts = extract_assertions(body, 1);
    if facts.len() != 1 {
        return Err(format!("expected one oracle, got {facts:?}"));
    }
    facts
        .into_iter()
        .next()
        .ok_or_else(|| "expected one oracle".to_string())
}

#[test]
fn an_unfilled_stub_expected_value_earns_no_strong_credit() -> Result<(), String> {
    let fact = only_fact(STUB_BODY)?;
    if fact.kind != OracleKind::Unknown || fact.strength != OracleStrength::Unknown {
        return Err(format!(
            "an unfilled todo!() expected value must not read as a discriminator: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_message_word_that_matches_the_placeholder_keeps_its_credit() -> Result<(), String> {
    // #14810 round 3: the token scan must not read the assertion message.
    // `expected` here is a word in the message, not a read of the local.
    let body = r#"
fn price_boundary_discriminator() {
    use super::*;
    let expected: u32 = todo!("x");
    assert_eq!(price(10), 7, "expected total");
}
"#;
    let fact = only_fact(body)?;
    if fact.kind != OracleKind::ExactValue || fact.strength != OracleStrength::Strong {
        return Err(format!(
            "a message word must not lower a concrete assertion: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn raw_literal_braces_only_read_in_format_arguments() -> Result<(), String> {
    for (operand, reads) in [
        (r##"r#"{"expected":1}"#"##, false),
        (r#"r"{expected}""#, false),
        (r#"format!("{expected}")"#, true),
        (r#"format!("{{expected}}")"#, false),
        (r#"format!(r"{expected}")"#, true),
        (r#"format!("{}", r"{expected}")"#, false),
        (r#"format!("{}", expected)"#, true),
    ] {
        let body = format!(
            "fn t() {{\n let expected: i32 = todo!(\"x\");\n assert_eq!(price(100), {operand});\n}}"
        );
        let fact = only_fact(&body)?;
        if reads {
            assert_eq!(
                (fact.kind, fact.strength),
                (OracleKind::Unknown, OracleStrength::Unknown),
                "{operand}"
            );
        } else {
            assert_eq!(fact.strength, OracleStrength::Strong, "{operand}");
            if operand.starts_with('r') {
                assert_eq!(fact.kind, OracleKind::ExactValue, "{operand}");
            }
        }
    }
    Ok(())
}

#[test]
fn macro_operands_read_templates_and_evaluated_values() {
    let placeholders = std::collections::BTreeSet::from([String::from("expected")]);
    for (operand, reads) in [
        (r#"write!(sink(), r"{expected}")"#, true),
        (r#"write!(sink(), "{}", r"{expected}")"#, false),
        (r#"write!(sink(), "{}", expected)"#, true),
        (r#"concat!(r"{expected}")"#, false),
        (r#"render!("{expected}")"#, true),
    ] {
        let assertion = format!("assert_eq!(result(), {operand})");
        assert_eq!(
            super::super::classify::assertion_reads_placeholder(&assertion, &placeholders),
            reads,
            "{operand}"
        );
    }
}

#[test]
fn a_placeholder_read_through_a_format_interpolation_still_lowers() -> Result<(), String> {
    // #14810 round 3: `format!("{expected}")` reads the placeholder, so
    // masking the literal must not hide it.
    let body = r#"
fn t() {
    let expected: i32 = todo!("x");
    assert_eq!(format!("{expected}"), "9_990");
}
"#;
    let fact = only_fact(body)?;
    if fact.strength != OracleStrength::Unknown {
        return Err(format!(
            "a format interpolation reads the placeholder: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_semicolon_inside_the_type_does_not_hide_the_placeholder() -> Result<(), String> {
    // #14810 round 3: the statement split must not break on the `;` in
    // `[i32; 3]`, or the initializer is never seen.
    let body = r#"
fn t() {
    let expected: [i32; 3] = todo!("x");
    assert_eq!(price(10), expected);
}
"#;
    let fact = only_fact(body)?;
    if fact.strength != OracleStrength::Unknown {
        return Err(format!(
            "a `;` inside the type must not hide the placeholder: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn an_equals_inside_the_generic_does_not_hide_the_placeholder() -> Result<(), String> {
    // #14810 round 3: the binding `=` must be the one at bracket depth 0,
    // not the `=` in `Item = u8`.
    let body = r#"
fn t() {
    let expected: Box<dyn Iterator<Item = u8>> = todo!("x");
    assert_eq!(price(10), expected);
}
"#;
    let fact = only_fact(body)?;
    if fact.strength != OracleStrength::Unknown {
        return Err(format!(
            "an `=` inside the generic must not hide the placeholder: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_semicolon_inside_an_array_length_does_not_hide_the_placeholder() -> Result<(), String> {
    // #14810 round 3: `[u8; 32]` is a shape `agent stub --write` can
    // actually emit (`u8` is std, `32` is a digit), so the depth-aware
    // split must keep it one statement.
    let body = r#"
fn t() {
    let expected: [u8; 32] = todo!("x");
    assert_eq!(price(10), expected);
}
"#;
    let fact = only_fact(body)?;
    if fact.strength != OracleStrength::Unknown {
        return Err(format!(
            "a `;` inside the array length must not hide the placeholder: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn an_equality_operator_in_the_initializer_is_not_the_binding() -> Result<(), String> {
    // #14810 round 3: the binding `=` is the first at depth 0, so the
    // `==` in the initializer is never mistaken for it. The placeholder
    // must survive that split: reading the last `=` instead would leave
    // `price(10)` as the initializer and wrongly keep a strong exact credit.
    let body = r#"
fn t() {
    let expected: bool = todo!("x") == price(10);
    assert_eq!(flag(), expected);
}
"#;
    let fact = only_fact(body)?;
    if fact.kind != OracleKind::Unknown || fact.strength != OracleStrength::Unknown {
        return Err(format!(
            "a misplaced `=` split must not hide the placeholder: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_string_literal_operand_is_not_a_read() -> Result<(), String> {
    // #14810 round 3: `"expected"` is text, not a read of the local.
    let body = r#"
fn t() {
    let expected: i32 = todo!("x");
    assert_eq!(result(), "expected");
}
"#;
    let fact = only_fact(body)?;
    if fact.kind != OracleKind::ExactValue || fact.strength != OracleStrength::Strong {
        return Err(format!(
            "a string literal operand must not lower the assertion: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_comment_inside_an_operand_is_not_a_read() -> Result<(), String> {
    // #14810 round 3: a comment is not a read of the local.
    let body = r#"
fn t() {
    let expected: i32 = todo!("x");
    assert_eq!(result(), 7 /* expected */);
}
"#;
    let fact = only_fact(body)?;
    if fact.kind != OracleKind::ExactValue || fact.strength != OracleStrength::Strong {
        return Err(format!(
            "a comment inside an operand must not lower the assertion: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn an_escaped_brace_in_a_format_string_is_not_a_read() -> Result<(), String> {
    // #14810 round 3: `{{expected}}` is the literal text `{expected}`.
    let body = r#"
fn t() {
    let expected: i32 = todo!("x");
    assert_eq!(result(), format!("{{expected}}"));
}
"#;
    let fact = only_fact(body)?;
    if fact.strength != OracleStrength::Strong {
        return Err(format!(
            "an escaped brace must not lower the assertion: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_format_spec_interpolation_is_a_read() -> Result<(), String> {
    // #14810 round 3: `{expected:?}` still reads the local.
    let body = r#"
fn t() {
    let expected: i32 = todo!("x");
    assert_eq!(result(), format!("{expected:?}"));
}
"#;
    let fact = only_fact(body)?;
    if fact.strength != OracleStrength::Unknown {
        return Err(format!(
            "a format-spec interpolation reads the placeholder: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_filled_expected_value_keeps_its_strong_credit() -> Result<(), String> {
    let filled = STUB_BODY.replace(
        r#"let expected: u32 = todo!("ripr: write the value `price` should return");"#,
        "let expected: u32 = 9_990;",
    );
    let fact = only_fact(&filled)?;
    if fact.kind != OracleKind::ExactValue || fact.strength != OracleStrength::Strong {
        return Err(format!(
            "a filled expected value must keep its exact credit: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_real_expression_expected_value_keeps_its_strong_credit() -> Result<(), String> {
    let computed = STUB_BODY.replace(
        r#"let expected: u32 = todo!("ripr: write the value `price` should return");"#,
        "let expected: u32 = price(amount, threshold);",
    );
    let fact = only_fact(&computed)?;
    if fact.kind != OracleKind::ExactValue || fact.strength != OracleStrength::Strong {
        return Err(format!(
            "a real expression expected value must keep its exact credit: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn every_diverging_placeholder_macro_is_read() -> Result<(), String> {
    for macro_name in ["todo!", "unimplemented!", "unreachable!", "panic!"] {
        let body = STUB_BODY.replace(
            r#"todo!("ripr: write the value `price` should return")"#,
            &format!(r#"{macro_name}("ripr: write the value")"#),
        );
        let fact = only_fact(&body)?;
        if fact.strength != OracleStrength::Unknown {
            return Err(format!(
                "`{macro_name}` must not earn strong credit: {fact:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn an_assertion_that_does_not_read_the_placeholder_keeps_its_credit() -> Result<(), String> {
    let body = STUB_BODY.replace(
        "assert_eq!(price(amount, threshold), expected);",
        "assert_eq!(price(amount, threshold), 9_990);",
    );
    let fact = only_fact(&body)?;
    if fact.kind != OracleKind::ExactValue || fact.strength != OracleStrength::Strong {
        return Err(format!(
            "an assertion that never reads the placeholder must keep its credit: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_placeholder_bound_name_is_collected_from_a_single_line_body() {
    let vars = placeholder_bound_variables(
        "fn t() { let expected: u32 = todo!(\"x\"); assert_eq!(price(1), expected); }",
    );
    assert!(vars.contains("expected"), "{vars:?}");
}

#[test]
fn a_second_binding_of_the_same_name_drops_it() {
    let vars = placeholder_bound_variables(
        "fn t() { let expected: u32 = todo!(\"x\"); let expected: u32 = 9_990; }",
    );
    assert!(vars.is_empty(), "{vars:?}");
}

#[test]
fn a_placeholder_in_a_comment_or_string_is_not_a_binding() {
    let vars = placeholder_bound_variables(
        "fn t() { // let expected: u32 = todo!(\"x\");\n let note = \"let expected = todo!()\"; }",
    );
    assert!(vars.is_empty(), "{vars:?}");
}

/// #14810 round 2: a non-`let` binding of the same name holds a real value
/// at the assertion, so the name must not be lowered.
#[test]
fn a_closure_parameter_of_the_same_name_drops_the_lowering() -> Result<(), String> {
    let body = r#"
fn t() {
    let expected: i32 = todo!("ripr: write the value");
    let check = |expected: i32| assert_eq!(price(10_000), expected);
    check(9_990);
}
"#;
    let vars = placeholder_bound_variables(body);
    if vars.contains("expected") {
        return Err(format!(
            "a closure parameter must drop the lowering: {vars:?}"
        ));
    }
    let fact = only_fact(body)?;
    if fact.strength != OracleStrength::Strong {
        return Err(format!(
            "a closure parameter keeps today's credit: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_match_arm_binding_of_the_same_name_drops_the_lowering() {
    let body = r#"
fn t() {
    let expected: i32 = todo!("ripr: write the value");
    match price(10_000) {
        expected => assert_eq!(expected, 9_990),
    }
}
"#;
    let vars = placeholder_bound_variables(body);
    assert!(!vars.contains("expected"), "{vars:?}");
}

#[test]
fn a_function_parameter_of_the_same_name_drops_the_lowering() {
    let vars = placeholder_bound_variables(
        "fn t() { let expected: i32 = todo!(\"x\"); } fn helper(expected: i32) -> i32 { expected }",
    );
    assert!(!vars.contains("expected"), "{vars:?}");
}

#[test]
fn a_for_pattern_of_the_same_name_drops_the_lowering() {
    let vars = placeholder_bound_variables(
        "fn t() { let expected: i32 = todo!(\"x\"); for expected in [1, 2] { assert_eq!(expected, 1); } }",
    );
    assert!(!vars.contains("expected"), "{vars:?}");
}

#[test]
fn an_if_let_pattern_of_the_same_name_drops_the_lowering() {
    let vars = placeholder_bound_variables(
        "fn t() { let expected: i32 = todo!(\"x\"); if let Some(expected) = f() { assert_eq!(expected, 1); } }",
    );
    assert!(!vars.contains("expected"), "{vars:?}");
}

#[test]
fn a_destructuring_let_of_the_same_name_drops_the_lowering() {
    let vars = placeholder_bound_variables(
        "fn t() { let expected: i32 = todo!(\"x\"); let (expected, other) = pair(); }",
    );
    assert!(!vars.contains("expected"), "{vars:?}");
}

#[test]
fn a_placeholder_with_no_other_binding_still_lowers() {
    let vars = placeholder_bound_variables(
        "fn t() { let expected: i32 = todo!(\"x\"); assert_eq!(price(1), expected); }",
    );
    assert!(vars.contains("expected"), "{vars:?}");
}

/// #14882: a terminal `Err` guard stands for `assert!(price(..) ==
/// expected)`, so an unfilled `expected` pins nothing on either adapter
/// path, while a real value keeps the twin's `relational_check` reading,
/// which the owner return pin may raise.
fn guard_body(initializer: &str) -> String {
    format!(
        "
fn boundary() -> Result<(), String> {{
    let expected: i32 = {initializer};
    if price(100, 100) != expected {{
        return Err(\"wrong\".into());
    }}
    Ok(())
}}
"
    )
}

fn guard_readings(body: &str) -> Result<[(OracleKind, OracleStrength); 2], String> {
    let lexical = only_fact(body)?;
    let parser =
        err_return_guard_oracles(body, 1, &super::super::PlaceholderScope::from_body(body));
    let [parser] = parser.as_slice() else {
        return Err(format!(
            "expected one parser-path guard oracle, got {parser:?}"
        ));
    };
    if !lexical.text.starts_with("if price(100, 100) != expected") {
        return Err(format!(
            "premise: the lexical oracle is the guard, got {lexical:?}"
        ));
    }
    Ok([
        (lexical.kind, lexical.strength),
        (parser.kind.clone(), parser.strength.clone()),
    ])
}

#[test]
fn a_terminal_guard_on_an_unfilled_expected_value_earns_no_strong_credit() -> Result<(), String> {
    for placeholder in ["todo!(\"write the value\")", "unimplemented!()"] {
        let body = guard_body(placeholder);
        for reading in guard_readings(&body)? {
            if reading != (OracleKind::Unknown, OracleStrength::Unknown) {
                return Err(format!(
                    "a guard on an unfilled {placeholder} must not read as a discriminator: {reading:?}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn a_terminal_guard_on_a_real_expected_value_keeps_its_reading() -> Result<(), String> {
    let body = guard_body("90");
    for reading in guard_readings(&body)? {
        if reading != (OracleKind::RelationalCheck, OracleStrength::Weak) {
            return Err(format!(
                "a guard on a real expected value keeps its twin's reading: {reading:?}"
            ));
        }
    }
    Ok(())
}

/// #14882: the weak `assert!(a == expected)` reading is lowered too,
/// because the owner return pin raises it to strong for the probe.
#[test]
fn a_weak_equality_on_an_unfilled_expected_value_is_lowered() -> Result<(), String> {
    let lowered = only_fact(
        "
fn t() {
    let expected: i32 = todo!(\"x\");
    assert!(price(100) == expected);
}
",
    )?;
    if lowered.kind != OracleKind::Unknown || lowered.strength != OracleStrength::Unknown {
        return Err(format!(
            "a weak read of a placeholder pins nothing: {lowered:?}"
        ));
    }
    let kept = only_fact(
        "
fn t() {
    let expected: i32 = 90;
    assert!(price(100) == expected);
}
",
    )?;
    if kept.kind != OracleKind::RelationalCheck {
        return Err(format!(
            "a filled value keeps its relational reading: {kept:?}"
        ));
    }
    // A placeholder the assertion never reads lowers nothing.
    let unrelated = only_fact(
        "
fn t() {
    let later: i32 = todo!(\"x\");
    assert!(price(100) == 90);
}
",
    )?;
    if unrelated.kind != OracleKind::RelationalCheck {
        return Err(format!(
            "an unread placeholder keeps the relational reading: {unrelated:?}"
        ));
    }
    Ok(())
}

/// #14882 review: a member or path segment that shares the placeholder's
/// name is not a read of the local, and neither is the brace text of an
/// ordinary string literal. A root read through a field is still a read.
#[test]
fn only_a_real_read_of_the_placeholder_lowers() -> Result<(), String> {
    let reading = |statement: &str| -> Result<(OracleKind, OracleStrength), String> {
        let body = format!(
            "fn t() -> Result<(), String> {{\n    let expected: i32 = todo!(\"x\");\n    {statement}\n    Ok(())\n}}\n"
        );
        let lexical = only_fact(&body)?;
        let parser =
            err_return_guard_oracles(&body, 1, &super::super::PlaceholderScope::from_body(&body));
        if statement.starts_with("if ") {
            let [parser] = parser.as_slice() else {
                return Err(format!(
                    "expected one guard oracle for {statement}: {parser:?}"
                ));
            };
            if (parser.kind.clone(), parser.strength.clone())
                != (lexical.kind.clone(), lexical.strength.clone())
            {
                return Err(format!(
                    "lexical and parser guard readings disagree for {statement}: {lexical:?} vs {parser:?}"
                ));
            }
        }
        Ok((lexical.kind, lexical.strength))
    };
    for kept in [
        "assert!(price(100) == fixture.expected);",
        "assert!(price(100) == Self::expected);",
        "assert!(render() == \"{expected}\");",
        "if render() != \"{expected}\" { return Err(\"wrong\".into()); }",
        "if price(100) != fixture.expected { return Err(\"wrong\".into()); }",
    ] {
        let got = reading(kept)?;
        if got.1 == OracleStrength::Unknown {
            return Err(format!("{kept} does not read the placeholder: {got:?}"));
        }
    }
    for lowered in [
        "assert!(price(100) == expected.value);",
        "assert!(render() == format!(\"{expected}\"));",
        "if price(100) != expected.value { return Err(\"wrong\".into()); }",
    ] {
        let got = reading(lowered)?;
        if got != (OracleKind::Unknown, OracleStrength::Unknown) {
            return Err(format!("{lowered} reads the placeholder: {got:?}"));
        }
    }
    Ok(())
}

/// A smoke reading claims no comparison and keeps its kind.
#[test]
fn a_smoke_reading_of_a_placeholder_keeps_its_kind() -> Result<(), String> {
    let fact = only_fact(
        "
fn t() {
    let expected: Option<i32> = todo!(\"x\");
    assert!(expected.is_some());
}
",
    )?;
    if fact.kind == OracleKind::Unknown {
        return Err(format!("a smoke reading is not lowered: {fact:?}"));
    }
    Ok(())
}

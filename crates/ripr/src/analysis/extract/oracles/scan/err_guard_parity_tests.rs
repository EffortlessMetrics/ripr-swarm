#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::{err_return_guard_assertion, extract_assertions, terminal_err_return_guard_oracle};
use crate::domain::{OracleKind, OracleStrength};

#[test]
fn terminal_guard_keeps_balanced_argument_groups_and_original_operands() -> Result<(), String> {
    for (condition, kind, strength) in [
        (
            "matches!({ score() }, 2)",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        ),
        (
            "matches! { packet, Packet { field: 2 } }",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        ),
        (
            "matches![score(r#\"{ raw \" && }\"#), _]",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        ),
        (
            "matches!(score(\"{ literal space }\"), _)",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        ),
    ] {
        let assertion = format!("assert!({condition});");
        let genuine = super::classify_assertion(&assertion);
        assert_eq!(genuine.kind, kind, "{assertion}");
        assert_eq!(genuine.strength, strength, "{assertion}");
        let guard = format!("if !{condition} {{ return Err(()); }}");
        let twin =
            err_return_guard_assertion(&guard).ok_or("balanced guard has no assertion twin")?;
        assert!(twin.contains(condition), "operand text changed: {twin}");
        let fact = terminal_err_return_guard_oracle(&guard, 6, &std::collections::BTreeSet::new())
            .ok_or("balanced guard has no oracle")?;
        assert_eq!(fact.line, 6);
        assert_eq!(fact.kind, kind, "{guard}");
        assert_eq!(fact.strength, strength, "{guard}");
        assert!(
            fact.text.contains(condition),
            "operand text changed: {}",
            fact.text
        );
    }
    let ordinary_call = "if !matches!(value, 2) { returnErr(()); }";
    assert!(err_return_guard_assertion(ordinary_call).is_none());
    assert!(
        terminal_err_return_guard_oracle(ordinary_call, 6, &std::collections::BTreeSet::new())
            .is_none()
    );
    Ok(())
}

#[test]
fn recovered_err_return_is_not_a_failure_oracle() -> Result<(), String> {
    let recovered_body = |value: i32| -> Result<(), ()> {
        if !matches!(value, 2) {
            return Err(()).or(Ok(()));
        }
        Ok(())
    };
    // Execute the actual Rust recovery operation before asking the source
    // recognizers: both original and wrong values succeed independently.
    for value in [2, 3] {
        if recovered_body(value).is_err() {
            return Err(format!("recovered Err unexpectedly failed for {value}"));
        }
    }
    for statement in [
        "if !matches!(value, 2) { return Err(()).or(Ok(())); }",
        "if !matches!(value, 2) { return Err(()).or(Ok(())) }",
    ] {
        assert!(
            err_return_guard_assertion(statement).is_none(),
            "{statement}"
        );
        assert!(
            terminal_err_return_guard_oracle(statement, 6, &std::collections::BTreeSet::new())
                .is_none(),
            "{statement}"
        );
        assert!(extract_assertions(statement, 6).is_empty(), "{statement}");
    }
    // The new expression boundary still permits a genuine terminal return
    // with either Rust terminator, including comments before that token.
    for statement in [
        "if !matches!(value, 2) { return Err(()) /* failure */; }",
        "if !matches!(value, 2) { return Err(()) /* failure */ }",
    ] {
        let fact =
            terminal_err_return_guard_oracle(statement, 6, &std::collections::BTreeSet::new())
                .ok_or("genuine terminal Err rejected")?;
        assert_eq!(fact.kind, OracleKind::ExactValue, "{statement}");
        assert_eq!(fact.strength, OracleStrength::Strong, "{statement}");
    }
    Ok(())
}

#[test]
fn quoted_return_text_and_prior_statements_are_not_terminal_failure_prefixes() -> Result<(), String>
{
    let quoted_body = |value: i32| -> Result<(), ()> {
        if !matches!(value, 2) {
            let message = "{returnErr(";
            let _ = message;
        }
        Ok(())
    };
    // This independent executed-Rust control establishes that the quoted
    // text cannot distinguish the original and wrong values.
    for value in [2, 3] {
        match quoted_body(value) {
            Ok(()) => {}
            Err(()) => {
                return Err(format!("quoted diagnostic unexpectedly failed for {value}"));
            }
        }
    }
    for statement in [
        "if !matches!(value, 2) { let message = \"{returnErr(\"; let _ = message; }",
        "if !matches!(value, 2) { /* {returnErr( */ }",
        "if !matches!(value, 2) { let _prior = (); return Err(()); }",
    ] {
        assert!(
            terminal_err_return_guard_oracle(statement, 10, &std::collections::BTreeSet::new())
                .is_none(),
            "{statement}"
        );
        assert!(
            err_return_guard_assertion(statement).is_none(),
            "quoted or unsupported body credited: {statement}"
        );
    }
    Ok(())
}

#[test]
fn concrete_bang_guard_twin_stays_relational() -> Result<(), String> {
    let guard = "if weight(4) != 12 { return Err(\"mismatch\"); }";
    let twin = err_return_guard_assertion(guard).ok_or("missing twin")?;
    assert!(twin.contains("weight(4) == 12"), "{twin}");
    let genuine = super::classify_assertion(&format!("{twin};"));
    if genuine.kind != OracleKind::RelationalCheck || genuine.strength != OracleStrength::Weak {
        return Err(format!(
            "source assert! twin stays relational at extract time: {genuine:?}"
        ));
    }
    let fact = terminal_err_return_guard_oracle(guard, 5, &std::collections::BTreeSet::new())
        .ok_or("missing guard oracle")?;
    if fact.kind != OracleKind::RelationalCheck || fact.strength != OracleStrength::Weak {
        return Err(format!("guard must stay relational: {fact:?}"));
    }
    Ok(())
}

#[test]
fn err_return_guard_is_an_oracle_equal_to_its_assert_twin() {
    // #3284: `if actual != expected { return Err(...) }` in a test body
    // is the manual expansion of a message-carrying assertion; leaving
    // it unrecognized made equivalent harness forms change the
    // credited oracle and, through it, the production gap accounting.
    let guard = extract_assertions(
        "if actual != expected {\n    return Err(anyhow!(\"actual={actual:?}\"));\n}\nOk(())\n",
        3,
    );
    assert!(
        guard
            .iter()
            .any(|fact| fact.kind == OracleKind::RelationalCheck),
        "the Err-return guard must be recognized: {guard:?}"
    );
    let twin = extract_assertions("assert!(actual == expected, \"actual={actual:?}\");\n", 3);
    let guard_best = guard
        .iter()
        .find(|fact| fact.kind == OracleKind::RelationalCheck)
        .map(|fact| (fact.kind.clone(), fact.strength.clone()));
    let twin_best = twin
        .iter()
        .find(|fact| fact.kind == OracleKind::RelationalCheck)
        .map(|fact| (fact.kind.clone(), fact.strength.clone()));
    assert_eq!(
        guard_best, twin_best,
        "the guard and its assert! twin must carry identical oracle meaning"
    );
    assert_eq!(
        guard_best.map(|(_, strength)| strength),
        Some(OracleStrength::Weak)
    );
}

#[test]
fn comment_only_or_compound_guards_never_credit() {
    // #3284 fail-closed gates: an Err return that is not the body's
    // first statement (commented out or in a string), and compound
    // conditions whose negation is not a single assert twin, produce
    // no oracle.
    let commented = extract_assertions(
        "if actual != expected { /* previously: return Err(\"m\") */ eprintln!(\"m\"); }
",
        3,
    );
    assert!(
        commented.is_empty(),
        "commented-out Err must not credit: {commented:?}"
    );
    let compound = extract_assertions(
        "if a != b || c != d { return Err(\"x\"); }
",
        3,
    );
    assert!(
        compound.is_empty(),
        "compound guard must stay unrecognized: {compound:?}"
    );
}

#[test]
fn negated_matcher_err_return_guard_is_an_oracle_equal_to_its_assert_twin() {
    // A negated matcher is structurally equivalent to its assertion
    // twin. Classify the condition, without importing Err or diagnostics
    // from the failure body as error-variant evidence.
    let guard = extract_assertions(
        "if !matches!(result, Expected::Good(_)) {\n    return Err(anyhow!(\"bad\"));\n}\n",
        3,
    );
    let twin = extract_assertions("assert!(matches!(result, Expected::Good(_)));", 3);
    assert_eq!(guard.len(), 1, "expected one consumed guard: {guard:?}");
    assert_eq!(twin.len(), 1, "expected one assertion twin: {twin:?}");
    let meaning = |facts: &[crate::analysis::facts::OracleFact]| {
        facts
            .first()
            .map(|fact| (fact.kind.clone(), fact.strength.clone()))
    };
    assert_eq!(meaning(&guard), meaning(&twin), "matcher twin parity");
    assert_eq!(
        meaning(&guard),
        Some((OracleKind::ExactValue, OracleStrength::Strong)),
        "the failure body's Err must not change the matcher oracle"
    );
}

#[test]
fn guard_conditions_without_structural_equivalence_stay_unrecognized() {
    // No inference from messages or opaque conditions: a guard whose
    // condition cannot be structurally negated into an assertion
    // contributes no oracle fact.
    for body in [
        "if opaque(result) {\n    return Err(anyhow!(\"bad\"));\n}\n",
        "if opaque(result) {\n    return Err(anyhow!(\"assert_eq!(actual, expected); matches!(result, Expected::Good(_))\"));\n}\n",
        "if matches!(result, Expected::Good(_)) {\n    return Err(anyhow!(\"bad\"));\n}\n",
    ] {
        let opaque = extract_assertions(body, 3);
        assert!(
            opaque.is_empty(),
            "opaque guard conditions must contribute zero facts: {body}: {opaque:?}"
        );
    }
}

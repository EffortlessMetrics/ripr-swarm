#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::arm_selection"))]
use super::*;
use crate::domain::{DeltaKind, ProbeFamily, ProbeId, SourceLocation, SymbolId};

fn owner(body: &str) -> FunctionSummary {
    use crate::analysis::facts::SharedFactSlice;
    FunctionSummary {
        id: SymbolId("src/lib.rs::reason".into()),
        name: "reason".into(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.to_string().into(),
        calls: SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: SharedFactSlice::empty(),
        source_role: crate::analysis::facts::FunctionSourceRole::Production,
        attrs: SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: SharedFactSlice::empty(),
        let_bindings: SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn match_probe(line: usize, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId(format!("probe:src_lib_rs:{line}:match_arm")),
        location: SourceLocation::new("src/lib.rs", line, 1),
        owner: Some(SymbolId("src/lib.rs::reason".into())),
        family: ProbeFamily::MatchArm,
        delta: DeltaKind::Value,
        before: None,
        after: Some(expression.into()),
        expression: expression.into(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn evaluate(body: &str, line: usize, arm: &str, selector: &str) -> MatchArmSelectionOutcome {
    evaluate_match_arm_selection(
        &owner(body),
        &match_probe(line, arm),
        MatchArmSelectorValue {
            text: selector,
            provenance: "test",
        },
        &match_arm_selection_source_digest(body),
        false,
    )
}

#[test]
fn match_arm_selection_witness_some5_selects_sibling_arm() {
    let body = "fn reason(x: Option<i32>) -> i32 {\n    match x {\n        Some(v) => v + 1,\n        None => 0,\n    }\n}";
    let outcome = evaluate(body, 4, "None => 0", "Some(5)");
    assert!(matches!(
        outcome,
        MatchArmSelectionOutcome::SelectedSibling { .. }
    ));
}

#[test]
fn match_arm_selection_witness_none_selects_current_arm() {
    let body = "fn reason(x: Option<i32>) -> i32 {\n    match x {\n        Some(v) => v + 1,\n        None => 0,\n    }\n}";
    let outcome = evaluate(body, 4, "None => 0", "None");
    assert!(matches!(
        outcome,
        MatchArmSelectionOutcome::SelectedCurrent { .. }
    ));
}

#[test]
fn match_arm_selection_witness_guard_fails_closed() {
    let body = "fn route(x: i32) -> i32 {\n    match x {\n        2 if x > 10 => 1,\n        2 => 2,\n        _ => 0,\n    }\n}";
    let outcome = evaluate(body, 3, "2 if x > 10 => 1", "2");
    assert!(matches!(
        outcome,
        MatchArmSelectionOutcome::Unresolved {
            reason: MatchArmSelectionUnresolvedReason::ArmGuard,
            ..
        }
    ));
}

#[test]
fn match_arm_selection_witness_lexical_fallback_is_unresolved() {
    let body = "fn reason(x: Option<i32>) -> i32 {\n    match x {\n        None => 0,\n        Some(v) => v,\n    }\n}";
    let outcome = evaluate_match_arm_selection(
        &owner(body),
        &match_probe(3, "None => 0"),
        MatchArmSelectorValue {
            text: "None",
            provenance: "test",
        },
        &match_arm_selection_source_digest(body),
        true,
    );
    assert!(matches!(
        outcome,
        MatchArmSelectionOutcome::Unresolved {
            reason: MatchArmSelectionUnresolvedReason::LexicalFallback,
            ..
        }
    ));
}

#[test]
fn match_arm_selection_witness_integer_literal_selects_matching_arm() {
    let body = "fn class(code: u16) -> u16 {\n    match code {\n        2 => 20,\n        3 => 30,\n        _ => 0,\n    }\n}";
    let outcome = evaluate(body, 3, "2 => 20", "2");
    assert!(matches!(
        outcome,
        MatchArmSelectionOutcome::SelectedCurrent { .. }
    ));
}

#[test]
fn match_arm_selection_witness_tuple_match_decision_is_representable() {
    let body = "fn relation(a: bool, b: bool) -> bool {\n    match (a, b) {\n        (true, true) => true,\n        _ => false,\n    }\n}";
    let outcome = evaluate(body, 3, "(true, true) => true", "(true, true)");
    assert!(matches!(
        outcome,
        MatchArmSelectionOutcome::Unresolved { .. }
            | MatchArmSelectionOutcome::SelectedCurrent { .. }
    ));
}

#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::drafted_boundary"))]
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::rust_index::ReturnFact;
use crate::domain::SymbolId;
use std::path::PathBuf;

/// The two-arm boundary owner the fixtures use, with the signature the
/// parameter reader scans and the returns the flow model registers.
fn owner(operator: &str, then_value: &str, else_value: &str) -> FunctionSummary {
    let body = format!(
        "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {{\n    if amount {operator} discount_threshold {{\n        {then_value}\n    }} else {{\n        {else_value}\n    }}\n}}\n"
    );
    FunctionSummary {
        id: SymbolId("src/lib.rs::discounted_total".to_string()),
        name: "discounted_total".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![
            ReturnFact {
                line: 3,
                text: then_value.to_string(),
            },
            ReturnFact {
                line: 5,
                text: else_value.to_string(),
            },
        ],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn rows(pairs: &[(&str, &str)]) -> Vec<Vec<String>> {
    pairs
        .iter()
        .map(|(amount, threshold)| vec![amount.to_string(), threshold.to_string()])
        .collect()
}

#[test]
fn boundary_rows_and_folded_branch_draft_the_concrete_assertion() -> Result<(), String> {
    let owner_fn = owner(">=", "amount - 10", "amount");
    let drafted = drafted_boundary_assertion(
        &owner_fn,
        "amount",
        "discount_threshold",
        "amount >= discount_threshold",
        2,
        &rows(&[("50", "100"), ("10_000", "100")]),
    )
    .ok_or_else(|| "draft".to_string())?;
    assert_eq!(drafted.arguments, vec!["100", "100"]);
    assert_eq!(drafted.expected.as_deref(), Some("90"));
    Ok(())
}

#[test]
fn strict_flip_reads_the_following_arm() -> Result<(), String> {
    // `amount > discount_threshold` fails at the equality boundary, so
    // the drafted value comes from the arm after the first one.
    let owner_fn = owner(">", "amount - 10", "amount");
    let drafted = drafted_boundary_assertion(
        &owner_fn,
        "amount",
        "discount_threshold",
        "amount > discount_threshold",
        2,
        &rows(&[("50", "100")]),
    )
    .ok_or_else(|| "draft".to_string())?;
    assert_eq!(drafted.arguments, vec!["100", "100"]);
    assert_eq!(drafted.expected.as_deref(), Some("100"));
    Ok(())
}

#[test]
fn reversed_predicate_operands_still_pin_the_observed_threshold() -> Result<(), String> {
    // `discount_threshold <= amount` orients the boundary on the left;
    // the caller passes the oriented operands, so the observed
    // threshold value still pins the drafted call.
    let owner_fn = owner("<=", "amount - 10", "amount");
    let drafted = drafted_boundary_assertion(
        &owner_fn,
        "amount",
        "discount_threshold",
        "discount_threshold <= amount",
        2,
        &rows(&[("50", "100")]),
    )
    .ok_or_else(|| "draft".to_string())?;
    assert_eq!(drafted.arguments, vec!["100", "100"]);
    assert_eq!(drafted.expected.as_deref(), Some("90"));
    Ok(())
}

#[test]
fn unfoldable_branch_keeps_the_input_side_only() -> Result<(), String> {
    let owner_fn = owner(">=", "amount / 2", "amount");
    let drafted = drafted_boundary_assertion(
        &owner_fn,
        "amount",
        "discount_threshold",
        "amount >= discount_threshold",
        2,
        &rows(&[("50", "100")]),
    )
    .ok_or_else(|| "input-side draft".to_string())?;
    assert_eq!(drafted.arguments, vec!["100", "100"]);
    assert_eq!(drafted.expected, None);
    Ok(())
}

#[test]
fn several_distinct_threshold_values_do_not_pin_a_boundary() {
    let owner_fn = owner(">=", "amount - 10", "amount");
    assert!(
        drafted_boundary_assertion(
            &owner_fn,
            "amount",
            "discount_threshold",
            "amount >= discount_threshold",
            2,
            &rows(&[("50", "100"), ("50", "200")]),
        )
        .is_none()
    );
}

#[test]
fn computed_arguments_refuse_the_concrete_call() {
    let owner_fn = owner(">=", "amount - 10", "amount");
    assert!(
        drafted_boundary_assertion(
            &owner_fn,
            "amount",
            "discount_threshold",
            "amount >= discount_threshold",
            2,
            &[vec!["50".to_string(), "base + 1".to_string()]],
        )
        .is_none()
    );
}

#[test]
fn compound_conditions_refuse() {
    let owner_fn = owner(">=", "amount - 10", "amount");
    assert!(
        drafted_boundary_assertion(
            &owner_fn,
            "amount",
            "discount_threshold",
            "amount >= discount_threshold && discount_threshold > 0",
            2,
            &rows(&[("50", "100")]),
        )
        .is_none()
    );
}

#[test]
fn early_return_without_else_keeps_the_expected_placeholder() -> Result<(), String> {
    // A strict predicate fails at the equality boundary; with an
    // early-return guard and no `else`, the failing boundary's arm is
    // not a plain tail value the reader can name, so the expected side
    // stays a placeholder while the concrete input side still emits.
    let body = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount > discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let owner_fn = FunctionSummary {
        id: SymbolId("src/lib.rs::discounted_total".to_string()),
        name: "discounted_total".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let drafted = drafted_boundary_assertion(
        &owner_fn,
        "amount",
        "discount_threshold",
        "amount > discount_threshold",
        2,
        &rows(&[("50", "100")]),
    )
    .ok_or_else(|| "expected an input-side draft".to_string())?;
    assert_eq!(drafted.arguments, vec!["100", "100"]);
    assert_eq!(drafted.expected, None);
    Ok(())
}

#[test]
fn non_parameter_operands_refuse() {
    let owner_fn = owner(">=", "amount - 10", "amount");
    assert!(
        drafted_boundary_assertion(
            &owner_fn,
            "amount",
            "DISCOUNT_THRESHOLD",
            "amount >= DISCOUNT_THRESHOLD",
            2,
            &rows(&[("50", "100")]),
        )
        .is_none()
    );
}

#[test]
fn folded_expected_arithmetic_is_exact_and_bounded() -> Result<(), String> {
    let owner_fn = owner(">=", "amount - 10 + 5", "amount");
    let drafted = drafted_boundary_assertion(
        &owner_fn,
        "amount",
        "discount_threshold",
        "amount >= discount_threshold",
        2,
        &rows(&[("50", "100")]),
    )
    .ok_or_else(|| "expected a drafted assertion".to_string())?;
    assert_eq!(drafted.expected.as_deref(), Some("95"));
    Ok(())
}

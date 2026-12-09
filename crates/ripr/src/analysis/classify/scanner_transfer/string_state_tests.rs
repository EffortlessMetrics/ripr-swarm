#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::scanner_transfer"))]
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::facts::FunctionSummary;
use crate::domain::SymbolId;
use std::path::PathBuf;

fn scanner_fn(name: &str, body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(format!("src/lib.rs::{name}")),
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 10,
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
    }
}

fn final_state(helper: &FunctionSummary, input: &str) -> Result<String, String> {
    let mut inputs = ExactInputs::new();
    inputs.insert("input".to_string(), input.to_string());
    match scanner_return_value(helper, &inputs) {
        Some(TypedValue::Str(state)) => Ok(state),
        Some(other) => Err(format!("final state must be a string, got {other:?}")),
        None => Err("scanner must resolve over an exact input".into()),
    }
}

const BODY: &str = "pub fn scan(input: &str) -> &'static str {\n    let mut state = \"text\";\n    for symbol in input.chars() {\n        state = match (state, symbol) {\n            (\"text\", ' ') => \"text\",\n            (\"text\", _) => \"word\",\n            (\"word\", ' ') => \"text\",\n            (\"word\", _) => \"word\",\n        };\n    }\n    state\n}";

#[test]
fn bare_identifier_arm_states_are_refused() -> Result<(), String> {
    // A bare single-segment identifier in an arm's state pattern or
    // next state may be a variable or binding; refusing it is the
    // token-coincidence guard.
    let pattern = BODY.replace("(\"text\", ' ') => \"text\",", "(text, ' ') => \"text\",");
    let helper = scanner_fn("scan", &pattern);
    assert!(
        scanner_return_value(&helper, &ExactInputs::new()).is_none(),
        "a bare identifier state pattern must not resolve"
    );
    let next = BODY.replace("(\"text\", ' ') => \"text\",", "(\"text\", ' ') => input,");
    let helper2 = scanner_fn("scan", &next);
    assert!(
        scanner_return_value(&helper2, &ExactInputs::new()).is_none(),
        "a bare identifier next state must not resolve"
    );
    // A bare identifier initial falls to the evaluator (variable
    // first); unbound, the scanner refuses it rather than reading
    // the text as a state.
    let initial = BODY.replace("let mut state = \"text\";", "let mut state = word;");
    let helper3 = scanner_fn("scan", &initial);
    assert!(
        scanner_return_value(&helper3, &ExactInputs::new()).is_none(),
        "an unbound bare identifier initial must not resolve"
    );
    Ok(())
}

#[test]
fn string_states_resolve_and_render_quoted() -> Result<(), String> {
    let helper = scanner_fn("scan", BODY);
    let mut inputs = ExactInputs::new();
    inputs.insert("input".to_string(), "\"ab\"".to_string());
    let value =
        scanner_return_value(&helper, &inputs).ok_or("string-state scanner must resolve")?;
    assert_eq!(value.render(), "\"word\"");
    assert_eq!(final_state(&helper, "\"ab \"")?, "text");
    Ok(())
}

#[test]
fn initial_state_from_exact_input_identifier() -> Result<(), String> {
    // The initial state itself comes from a bound parameter.
    let body = BODY.replace("let mut state = \"text\";", "let mut state = start;");
    let helper = scanner_fn("scan", &body);
    let mut inputs = ExactInputs::new();
    inputs.insert("input".to_string(), "\" \"".to_string());
    inputs.insert("start".to_string(), "\"word\"".to_string());
    match scanner_return_value(&helper, &inputs) {
        Some(TypedValue::Str(state)) => assert_eq!(state, "text"),
        other => return Err(format!("must resolve from bound start, got {other:?}")),
    }
    Ok(())
}

#[test]
fn escaped_or_empty_string_states_fail_closed() -> Result<(), String> {
    // Escapes are not plain string states: no resolution.
    let body = BODY.replace(
        "(\"text\", ' ') => \"text\",",
        "(\"text\", ' ') => \"te\\\"xt\",",
    );
    let helper = scanner_fn("scan", &body);
    assert!(
        scanner_return_value(&helper, &ExactInputs::new()).is_none(),
        "an escaped state literal must not resolve"
    );
    // Empty string state: not a state token.
    let body2 = BODY.replace("(\"text\", ' ') => \"text\",", "(\"text\", ' ') => \"\",");
    let helper2 = scanner_fn("scan", &body2);
    assert!(
        scanner_return_value(&helper2, &ExactInputs::new()).is_none(),
        "an empty state literal must not resolve"
    );
    Ok(())
}

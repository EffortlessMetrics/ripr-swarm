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

fn inputs(rows: &[(&str, &str)]) -> ExactInputs {
    rows.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn final_state(helper: &FunctionSummary, input: &str) -> Result<String, String> {
    match scanner_return_value(helper, &inputs(&[("input", input)])) {
        Some(TypedValue::Str(state)) => Ok(state),
        Some(other) => Err(format!("final state must be a string, got {other:?}")),
        None => Err("scanner must resolve over an exact input".into()),
    }
}

const BODY: &str = "pub fn scan(input: &str) -> State {
    let mut state = State::Text;
    for symbol in input.chars() {
        state = match (state, symbol) {
            (State::Text, ' ') => State::Text,
            (State::Text, _) => State::Word,
            (State::Word, ' ') => State::Text,
            (State::Word, _) => State::Word,
        };
    }
    state
}";

#[test]
fn scanner_resolves_exact_final_state() -> Result<(), String> {
    let helper = scanner_fn("scan", BODY);
    assert_eq!(final_state(&helper, "\"ab\"")?, "State::Word");
    assert_eq!(final_state(&helper, "\"ab \"")?, "State::Text");
    Ok(())
}

#[test]
fn scanner_step_bound_is_a_named_limit() -> Result<(), String> {
    let helper = scanner_fn("scan", BODY);
    let long = format!("\"{}\"", "a".repeat(MAX_SCANNER_STEPS + 1));
    let resolved = scanner_return_value(&helper, &inputs(&[("input", long.as_str())]));
    assert!(
        resolved.is_none(),
        "an input beyond the step bound must stop, got {resolved:?}"
    );
    // At exactly the bound it still resolves.
    let at_bound = format!("\"{}\"", "a".repeat(MAX_SCANNER_STEPS));
    assert_eq!(final_state(&helper, &at_bound)?, "State::Word");
    Ok(())
}

#[test]
fn data_dependent_and_non_literal_shapes_fail_closed() -> Result<(), String> {
    // Computed iterable (not an exact input): no resolution.
    let helper = scanner_fn("scan", BODY);
    assert!(
        scanner_return_value(&helper, &inputs(&[])).is_none(),
        "a missing input must not resolve"
    );
    // A non-literal arm (method call as next state): no resolution.
    let body = BODY.replace(
        "(State::Text, ' ') => State::Text,",
        "(State::Text, ' ') => State::parse(' '),",
    );
    let helper2 = scanner_fn("scan", &body);
    assert!(
        scanner_return_value(&helper2, &inputs(&[("input", "\"a\"")])).is_none(),
        "a non-literal next state must not resolve"
    );
    // A body with an extra mutation inside the loop: no resolution.
    let body3 = BODY.replace(
        "        state = match (state, symbol) {",
        "        seen = true;
        state = match (state, symbol) {",
    );
    let helper3 = scanner_fn("scan", &body3);
    assert!(
        scanner_return_value(&helper3, &inputs(&[("input", "\"a\"")])).is_none(),
        "an extra loop mutation must not resolve"
    );
    // The non-scanner let-chain body stays with the other authority.
    let plain = "pub fn one() -> u8 {
    let v = 1;
    v
}";
    let helper4 = scanner_fn("one", plain);
    assert!(scanner_return_value(&helper4, &inputs(&[])).is_none());
    Ok(())
}

#[test]
fn wildcard_and_explicit_arm_precedence_is_exact() -> Result<(), String> {
    // Space matches the explicit arm (Text stays Text); every other
    // symbol falls to the wildcard (Text -> Word). Source order is
    // authoritative: a wildcard placed before an explicit arm wins
    // first, exactly like the Rust match.
    let reordered = BODY.replace(
        "            (State::Text, ' ') => State::Text,
            (State::Text, _) => State::Word,",
        "            (State::Text, _) => State::Word,
            (State::Text, ' ') => State::Text,",
    );
    assert_ne!(reordered, BODY, "the reordered-arm substitution must apply");
    let reordered_helper = scanner_fn("scan", &reordered);
    assert_eq!(final_state(&reordered_helper, "\" \"")?, "State::Word");
    let helper = scanner_fn("scan", BODY);
    assert_eq!(final_state(&helper, "\" \"")?, "State::Text");
    assert_eq!(final_state(&helper, "\"x\"")?, "State::Word");
    Ok(())
}

#[test]
fn wildcard_state_arm_matches_any_state_in_source_order() -> Result<(), String> {
    // `(_, _)` is the final catch-all an exhaustive `&str` match
    // needs. It takes every state no earlier arm took, and an
    // earlier explicit arm still wins.
    let catch_all = BODY.replace(
        "            (State::Word, _) => State::Word,",
        "            (_, _) => State::Word,",
    );
    assert_ne!(catch_all, BODY, "the catch-all substitution must apply");
    let helper = scanner_fn("scan", &catch_all);
    assert_eq!(final_state(&helper, "\"ab\"")?, "State::Word");
    assert_eq!(final_state(&helper, "\"ab \"")?, "State::Text");
    let early = BODY.replace(
        "            (State::Text, ' ') => State::Text,",
        "            (_, _) => State::Text,\n            (State::Text, ' ') => State::Text,",
    );
    assert_ne!(early, BODY, "the early catch-all substitution must apply");
    let early_helper = scanner_fn("scan", &early);
    assert_eq!(final_state(&early_helper, "\"ab\"")?, "State::Text");
    Ok(())
}

#[test]
fn quoted_underscore_state_is_a_literal_not_the_catch_all() -> Result<(), String> {
    // `("_", ' ')` matches only the literal state `_`; it must not
    // take the `"text"` state the way a bare `_` pattern would.
    let body = "pub fn scan(input: &str) -> &'static str {
    let mut state = \"text\";
    for symbol in input.chars() {
        state = match (state, symbol) {
            (\"_\", ' ') => \"word\",
            (\"text\", _) => \"text\",
            (_, _) => \"text\",
        };
    }
    state
}";
    let helper = scanner_fn("scan", body);
    assert_eq!(final_state(&helper, "\" \"")?, "text");
    Ok(())
}

#[test]
fn quoted_underscore_symbol_is_a_literal_not_a_wildcard() -> Result<(), String> {
    // A quoted `'_'` is a literal underscore match; only a bare `_`
    // is the wildcard. Under the old quote-trimming the quoted arm
    // degraded to the wildcard and swallowed every symbol.
    let underscore = BODY.replace(
        "            (State::Text, ' ') => State::Text,
            (State::Text, _) => State::Word,",
        "            (State::Text, '_') => State::Word,
            (State::Text, _) => State::Text,",
    );
    assert_ne!(
        underscore, BODY,
        "the underscore-arm substitution must apply"
    );
    let helper = scanner_fn("scan", &underscore);
    // A non-underscore symbol reaches the wildcard and stays Text;
    // the quoted '_' arm must not take it.
    assert_eq!(final_state(&helper, "\"x\"")?, "State::Text");
    // The literal underscore itself takes the quoted arm.
    assert_eq!(final_state(&helper, "\"_\"")?, "State::Word");
    Ok(())
}

#[test]
fn escaped_char_literals_fail_closed() -> Result<(), String> {
    // `'\''` under naive quote-trimming degraded to a backslash
    // match; the evaluator must refuse the whole scanner instead.
    let quote = BODY.replace(
        "(State::Text, ' ') => State::Text,",
        "(State::Text, '\\'') => State::Word,",
    );
    assert_ne!(quote, BODY, "the escaped-quote substitution must apply");
    let helper = scanner_fn("scan", &quote);
    assert!(
        scanner_return_value(&helper, &inputs(&[("input", "\"x\"")])).is_none(),
        "an escaped char literal must refuse the scanner"
    );
    let newline = BODY.replace(
        "(State::Text, ' ') => State::Text,",
        "(State::Text, '\\n') => State::Word,",
    );
    assert_ne!(newline, BODY, "the escaped-newline substitution must apply");
    let helper2 = scanner_fn("scan", &newline);
    assert!(
        scanner_return_value(&helper2, &inputs(&[("input", "\"x\"")])).is_none(),
        "an escaped char literal must refuse the scanner"
    );
    Ok(())
}

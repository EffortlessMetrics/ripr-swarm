//! A bare assertion against a return that was no `bool` before the edit.
//!
//! `assert not f(6)` pins `False` only against the other `bool`. When the edit
//! turns `return None` into `return False`, or `return n` into `return n > 0`,
//! the assertion passes on both versions wherever the two values are both true
//! or both false, so it is a smoke check of that edit (#21717). The same holds
//! for an edit of a value above several returns: which of them is taken may not
//! change.

use super::super::approx_band::parse_expression;
use super::super::{PythonAssertion, PythonOracleShape, PythonOwner, PythonTest};
use super::bool_valued;
use crate::domain::{OracleKind, OracleStrength};
use rustpython_parser::ast::{self, Constant, Expr};

/// `tests` with each bare assertion of a `bool` read as a smoke check again,
/// or `None` where the edit keeps its credit or no test holds such an assertion.
pub(in super::super) fn tests_blind_to_it(
    old_line: Option<&str>,
    new_line: &str,
    owner: &PythonOwner,
    source: Option<&str>,
    tests: &[PythonTest],
) -> Option<Vec<PythonTest>> {
    let source = source.unwrap_or_default();
    let blind = match returned(new_line) {
        Some(new) => may_agree_in_truth(&returned(old_line?)?, &new, declares_bool(owner, source)),
        // An edit above the `return` that is taken either way
        // (`val.lower()` to `val.casefold()`, RIPR-SPEC-0108).
        None => {
            !is_condition(new_line) && returns(owner, source) > 1 && !declares_bool(owner, source)
        }
    };
    if !blind
        || !tests
            .iter()
            .any(|test| test.assertions.iter().any(reads_only_truth))
    {
        return None;
    }
    let mut tests = tests.to_vec();
    for assertion in tests.iter_mut().flat_map(|test| &mut test.assertions) {
        if reads_only_truth(assertion) {
            assertion.gate_text = assertion.text.clone();
            assertion.oracle_kind = OracleKind::SmokeOnly;
            assertion.oracle_strength = OracleStrength::Smoke;
            assertion.oracle_shape = PythonOracleShape::BroadSmokeAssertion;
        }
    }
    Some(tests)
}

/// Whether `assertion` holds its strength from [`super::credit`] and passes for
/// every true (or every false) value: `assert f(x)`, `assert not f(x)`,
/// `assertTrue(f(x))`. `f(x) is True` and `assertIs` tell `True` from `1`.
fn reads_only_truth(assertion: &PythonAssertion) -> bool {
    let Some(call) = &assertion.bare_bool_call else {
        return false;
    };
    let around = assertion.text.replacen(&call.call_text, "", 1);
    assertion.oracle_strength == OracleStrength::Strong
        && assertion
            .gate_text
            .strip_prefix("assert ")
            .and_then(|text| text.strip_prefix(call.call_text.as_str()))
            .is_some_and(|rest| matches!(rest, " == True" | " == False"))
        && !around.contains(" is ")
        && !around.contains("assertIs")
}

/// The value of a `return` that stands on one line.
fn returned(line: &str) -> Option<Expr> {
    let value = line.trim().strip_prefix("return")?;
    if value.trim().is_empty() || value.trim_start().starts_with('#') {
        return parse_expression("None");
    }
    value
        .starts_with([' ', '(', '['])
        .then(|| parse_expression(value.trim()))?
}

fn may_agree_in_truth(old: &Expr, new: &Expr, declares_bool: bool) -> bool {
    let is_bool = |value: &Expr| bool_valued(value, &[], &[], true);
    if is_bool(old) {
        return false;
    }
    match (truth(old), truth(new)) {
        (Some(old), Some(new)) => old == new,
        (Some(_), None) => true,
        // A declared `bool`, and an operand the reading of the new line does
        // not type either, say nothing against the old value.
        _ => !declares_bool && (is_bool(new) || !matches!(old, Expr::BoolOp(_))),
    }
}

/// Whether a literal is true, for the literals whose truth is plain.
fn truth(value: &Expr) -> Option<bool> {
    let Expr::Constant(ast::ExprConstant { value, .. }) = value else {
        return None;
    };
    Some(match value {
        Constant::None => false,
        Constant::Bool(value) => *value,
        Constant::Str(text) => !text.is_empty(),
        Constant::Bytes(bytes) => !bytes.is_empty(),
        Constant::Int(number) => number.to_string() != "0",
        Constant::Float(number) => *number != 0.0,
        _ => true,
    })
}

fn is_condition(line: &str) -> bool {
    let word = line.trim_start();
    let end = word
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(word.len());
    matches!(&word[..end], "if" | "elif" | "else" | "while")
}

fn lines_of<'s>(owner: &PythonOwner, source: &'s str) -> impl Iterator<Item = &'s str> {
    source
        .lines()
        .skip(owner.start_line.saturating_sub(1))
        .take(owner.end_line.saturating_sub(owner.start_line) + 1)
}

fn returns(owner: &PythonOwner, source: &str) -> usize {
    lines_of(owner, source)
        .filter(|line| returned(line).is_some() || line.contains(": return "))
        .count()
}

/// Whether the header of `owner` ends in `-> bool:`.
fn declares_bool(owner: &PythonOwner, source: &str) -> bool {
    lines_of(owner, source)
        .map(|line| line.split(" #").next().unwrap_or_default().trim_end())
        .find(|line| line.ends_with(':'))
        .is_some_and(|line| line.trim_end_matches(':').trim_end().ends_with("-> bool"))
}

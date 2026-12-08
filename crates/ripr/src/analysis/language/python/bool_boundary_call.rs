//! A related test that already puts the changed boundary input through an
//! uncredited truthiness assertion (#17344).
//!
//! `self.assertFalse(exactly_n([], -1))`, `self.assertTrue(f(2))`,
//! `assert f(2)` and `assert not f(2)` stay smoke oracles unless #13620's
//! narrow bool-owner exception credits them (a provably `bool` owner, literal
//! arguments, no patching): static evidence cannot tell whether the
//! truthiness of the result moves with the edit. When such an assertion's
//! own owner call binds inputs for which the old and the new changed
//! comparison evaluate differently, the test may already catch the edit, so a
//! repair card that asks for that boundary assertion is not established. The
//! finding stays `weakly_exposed` with the limitation disclosed and no repair
//! target; the assertion itself is never credited. A test that patches the
//! owner may not run it at all; withholding the card there is the fail-closed
//! direction too, since strengthening a patched assertion would not
//! discriminate the edit either.
//!
//! The rule reads one changed line on each side: `if`/`elif`/`while <cmp>:`
//! or `return <cmp>`, where `<cmp>` is one comparison between a stable owner
//! parameter, a literal or an unrebound module constant (the operand grammar
//! of `connective_swap.rs`). Inputs come from the owner calls the boundary
//! rule binds (`boundary.rs`); a call or comparison it cannot read leaves the
//! finding to the other rules.

use super::approx_band::parse_expression;
use super::boundary::{
    CallRow, owner_call_names, owner_call_rows_for_candidate, static_operand, unrebound_constants,
};
use super::connective_swap::{Token, compare, comparison, simple_operand, spellings};
use super::guard_activation::name_rebound_in_owner;
use super::module_constants::PythonModuleConstant;
use super::related_tests::PythonRelatedCandidate;
use super::{PythonAssertion, PythonOwner, expr_full_name};
use crate::domain::OracleStrength;
use rustpython_parser::Tok;
use rustpython_parser::ast::{self, Expr};
use std::path::PathBuf;

/// The first uncredited truthiness assertion found to call the owner with an
/// input the edit treats differently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UncreditedBoolBoundaryCall {
    pub(super) test_name: String,
    pub(super) file: PathBuf,
    pub(super) line: usize,
    pub(super) assertion: String,
}

impl UncreditedBoolBoundaryCall {
    pub(super) fn evidence(&self) -> String {
        format!(
            "uncredited_bool_boundary_call: {}:{} {} `{}`",
            // Stable slash separators, as `output::path::display_path`
            // writes them; `analysis` does not depend on `output`.
            self.file.to_string_lossy().replace('\\', "/"),
            self.line,
            self.test_name,
            self.assertion
        )
    }

    pub(super) fn missing(&self, owner: &str) -> String {
        format!(
            "Related test `{}` already calls `{owner}` with an input the changed comparison treats differently, but asserts the result with a truthiness form (`{}`) that static evidence does not credit as an exact pin; it may already catch this change, so no repair target is named. Run that test against the change, or assert the exact result (`assertEqual`/`==`) so static evidence can read it.",
            self.test_name, self.assertion
        )
    }
}

pub(super) fn uncredited_bool_boundary_call(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<UncreditedBoolBoundaryCall> {
    let new = changed_comparison(line_text)?;
    let old = changed_comparison(old_line_text?)?;
    if old == new {
        return None;
    }
    let constants = unrebound_constants(owner, related_candidates);
    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        let Some(rows) = owner_call_rows_for_candidate(owner, &constants, candidate) else {
            continue;
        };
        let names = owner_call_names(owner, test, false);
        for assertion in test.assertions.iter().filter(|assertion| {
            assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                && truthiness_owner_assertion(assertion, &names)
        }) {
            let last = assertion.line + assertion.text.lines().count().saturating_sub(1);
            let splits = rows.iter().any(|row| {
                row.file == test.file
                    && (assertion.line..=last).contains(&row.line)
                    && splits_comparison(row, &old, &new, owner, owner_source, &constants)
            });
            if splits {
                return Some(UncreditedBoolBoundaryCall {
                    test_name: test.name.clone(),
                    file: test.file.clone(),
                    line: assertion.line,
                    assertion: assertion.text.trim().to_string(),
                });
            }
        }
    }
    None
}

/// The single comparison a changed `if`/`elif`/`while` or `return` line
/// tests, as spelled; None for any other line or operand shape.
fn changed_comparison(line: &str) -> Option<String> {
    let tokens = spellings(line)?;
    let body: &[Token] = match tokens.split_first()? {
        ((Tok::If | Tok::Elif | Tok::While, _), rest) => match rest.split_last()? {
            ((Tok::Colon, _), body) => body,
            _ => return None,
        },
        ((Tok::Return, _), rest) => rest,
        _ => return None,
    };
    if !body.iter().any(|(tok, _)| comparison(tok).is_some()) {
        return None;
    }
    simple_operand(body)
}

/// Whether the old and the new comparison read this call's inputs to
/// different truth values.
fn splits_comparison(
    row: &CallRow,
    old: &str,
    new: &str,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    constants: &[PythonModuleConstant],
) -> bool {
    match (
        comparison_truth(old, row, owner, owner_source, constants),
        comparison_truth(new, row, owner, owner_source, constants),
    ) {
        (Some(before), Some(after)) => before != after,
        _ => false,
    }
}

/// The truth value of one `x <cmp> y` comparison for one call row, or None
/// when an operand does not resolve to a literal.
fn comparison_truth(
    condition: &str,
    row: &CallRow,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    constants: &[PythonModuleConstant],
) -> Option<bool> {
    let tokens = spellings(condition)?;
    let at = tokens
        .iter()
        .position(|(tok, _)| comparison(tok).is_some())?;
    let operator = comparison(&tokens[at].0)?;
    let side = |part: &[Token]| -> Option<String> {
        match part {
            [(Tok::Name { .. }, name)] => name_value(name, row, owner, owner_source, constants),
            _ => static_operand(
                &part
                    .iter()
                    .map(|(_, text)| text.as_str())
                    .collect::<String>(),
                constants,
            ),
        }
    };
    compare(&side(&tokens[..at])?, operator, &side(&tokens[at + 1..])?)
}

/// A name's literal value for one call row: an owner parameter the body
/// never rebinds, read from the call, or a module constant. Only a withheld
/// repair target rides on this reading, so a parameter counts once no
/// binding of it is found in the owner body, even where a loop keeps
/// `term_facts` from calling it stable.
fn name_value(
    name: &str,
    row: &CallRow,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    constants: &[PythonModuleConstant],
) -> Option<String> {
    if owner
        .parameters
        .iter()
        .any(|parameter| parameter.name == name)
    {
        let stable = owner.term_facts.is_stable_parameter(name)
            || owner_source.is_some_and(|source| !name_rebound_in_owner(source, owner, name));
        return stable
            .then(|| row.bindings.get(name).map(|binding| binding.value.clone()))
            .flatten();
    }
    static_operand(name, constants)
}

/// `assert owner(..)`, `assert not owner(..)`, `x.assertTrue(owner(..))` or
/// `x.assertFalse(owner(..))`: a truthiness check made directly on an owner
/// call. The receiver is not checked; a project helper with the same name is
/// treated the same, which only withholds a repair card.
fn truthiness_owner_assertion(assertion: &PythonAssertion, names: &[String]) -> bool {
    let owner_call = |expr: &Expr| {
        matches!(expr, Expr::Call(call)
            if expr_full_name(call.func.as_ref()).is_some_and(|name| names.contains(&name)))
    };
    let text = assertion.text.trim();
    if let Some(rest) = text.strip_prefix("assert")
        && rest.starts_with([' ', '('])
    {
        let gate = assertion.gate_text.trim();
        let Some(expr) = gate
            .strip_prefix("assert")
            .and_then(|rest| parse_expression(rest.trim()))
        else {
            return false;
        };
        return match &expr {
            Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::Not => owner_call(&unary.operand),
            other => owner_call(other),
        };
    }
    let Some(Expr::Call(call)) = parse_expression(text) else {
        return false;
    };
    matches!(call.func.as_ref(), Expr::Attribute(attribute)
        if matches!(attribute.attr.as_str(), "assertTrue" | "assertFalse"))
        && call.args.first().is_some_and(owner_call)
}

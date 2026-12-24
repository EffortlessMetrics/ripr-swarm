//! An uncredited bare boolean assertion that already calls the owner on the
//! changed boundary (#17344).
//!
//! `self.assertFalse(exactly_n([], -1))` stays smoke when `bool_oracle.rs`
//! cannot prove `exactly_n` returns a `bool` (#13620): a truthiness check on
//! an arbitrary value does not pin one result. Keeping it uncredited is
//! honest. Promoting the finding to a ready repair card is not: the test calls
//! the owner with the very input the changed predicate splits on, so it may
//! already fail on the edit, and a card would send the user to write a test
//! the suite already has.
//!
//! The assertion shapes are the truthiness forms `bool_oracle.rs` reads
//! (`assert f(..)`, `assert not f(..)`, `assert f(..) is True`,
//! `self.assertTrue/assertFalse(f(..))`, `self.assertIs(f(..), False)`),
//! with any arguments: `bool_oracle` keeps scalar-literal calls only because
//! it credits a pin, and this pass credits nothing. It reads each such
//! assertion as the exact pin it would be for a `bool` owner
//! (`assert f(..) == False`) and asks the shared boundary rule
//! (`boundary.rs`) whether that call places the changed comparison's operands
//! on the boundary. When one does, the finding keeps its verdict but carries
//! no repair target: the unread result is a disclosed limitation, never a
//! missing discriminator. The read is used only to withhold a repair; it never
//! credits `exposed`.

use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{BoundaryActivation, python_boundary_evidence};
use super::related_tests::{PythonRelatedCandidate, PythonRelationKind};
use super::{PythonOracleShape, PythonOwner, PythonTest};
use crate::domain::{OracleKind, OracleStrength, OwnerKind};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use rustpython_parser::{Mode, parse};

/// The uncredited assertion that calls `owner` at the changed boundary, as
/// `(test name, assertion text)`, or None when no such assertion exists or
/// the boundary rule cannot place it.
pub(super) fn uncredited_bool_assertion_at_boundary(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<(String, String)> {
    if owner.owner_kind != Some(OwnerKind::Function) {
        return None;
    }
    // Each related test reduced to its uncredited truthiness assertions on the
    // owner, each re-read as the exact pin it would be for a `bool` owner.
    let promoted: Vec<(PythonTest, PythonRelationKind, Option<&str>)> = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .filter_map(|candidate| {
            // Read each assertion once, and clone only a test that has one:
            // the substring check skips the parse for unrelated assertions.
            let reads: Vec<Option<(String, bool)>> = candidate
                .test
                .assertions
                .iter()
                .map(|assertion| {
                    (assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                        && assertion.text.contains(owner.name.as_str()))
                    .then(|| truthiness_read(&assertion.text, &owner.name))
                    .flatten()
                    // A unittest form counts only when its class visibly
                    // keeps unittest's own assert (#17880): a replaced
                    // `assertTrue` may pass on any value.
                    .filter(|(_, _, unittest)| !unittest || assertion.stock_unittest_receiver)
                    .map(|(call, expected, _)| (call, expected))
                })
                .collect();
            if reads.iter().all(Option::is_none) {
                return None;
            }
            let mut test = candidate.test.clone();
            let mut reads = reads.into_iter();
            test.assertions.retain_mut(|assertion| {
                let Some((call, expected)) = reads.next().flatten() else {
                    return false;
                };
                assertion.gate_text = format!(
                    "assert {call} == {}",
                    if expected { "True" } else { "False" }
                );
                assertion.oracle_kind = OracleKind::ExactValue;
                assertion.oracle_strength = OracleStrength::Strong;
                assertion.oracle_shape = PythonOracleShape::ExactAssertion;
                true
            });
            Some((test, candidate.relation, candidate.forwarder))
        })
        .collect();
    if promoted.is_empty() {
        return None;
    }
    let candidates: Vec<PythonRelatedCandidate<'_>> = promoted
        .iter()
        .map(|(test, relation, forwarder)| PythonRelatedCandidate {
            test,
            relation: *relation,
            forwarder: *forwarder,
        })
        .collect();
    let evidence = python_boundary_evidence(
        None,
        line_text,
        old_line_text,
        owner,
        owner_source,
        &candidates,
        focus,
    )?;
    if evidence.activation != BoundaryActivation::Observed {
        return None;
    }
    // The witness must be the asserted call itself, not another owner call in
    // the same test body that the row reader also saw.
    promoted.iter().find_map(|(test, _, _)| {
        test.assertions.iter().find_map(|assertion| {
            evidence
                .observed_calls
                .iter()
                .any(|(file, line, _)| *file == test.file && *line == assertion.line)
                .then(|| (test.name.clone(), assertion.text.trim().to_string()))
        })
    })
}

/// The owner call a truthiness assertion checks, with the boolean it expects:
/// `assert owner(..)` / `self.assertTrue(owner(..))` expect `True`, `assert
/// not owner(..)` / `self.assertFalse(owner(..))` expect `False`, and an
/// `is True` / `is False` identity (or `self.assertIs(owner(..), False)`)
/// expects its literal. The callee must be the bare owner name.
#[cfg(test)]
pub(super) fn truthiness_call_on(assertion_text: &str, owner_name: &str) -> Option<(String, bool)> {
    truthiness_read(assertion_text, owner_name).map(|(call, expected, _)| (call, expected))
}

/// [`truthiness_call_on`], also saying whether the form is a unittest
/// `self.assert*` call.
fn truthiness_read(assertion_text: &str, owner_name: &str) -> Option<(String, bool, bool)> {
    let text = assertion_text.trim();
    let Ok(Mod::Module(module)) = parse(text, Mode::Module, "<assertion>") else {
        return None;
    };
    let [statement] = module.body.as_slice() else {
        return None;
    };
    let (inner, expected, unittest) = match statement {
        Stmt::Assert(assert) => {
            let (inner, expected) = assert_truthiness(assert.test.as_ref())?;
            (inner, expected, false)
        }
        Stmt::Expr(expression) => {
            let (inner, expected) = unittest_truthiness(expression.value.as_ref())?;
            (inner, expected, true)
        }
        _ => return None,
    };
    let Expr::Call(call) = inner else {
        return None;
    };
    let Expr::Name(callee) = call.func.as_ref() else {
        return None;
    };
    if callee.id.as_str() != owner_name {
        return None;
    }
    let range = ast::Ranged::range(inner);
    let call_text = text.get(usize::from(range.start())..usize::from(range.end()))?;
    Some((call_text.to_string(), expected, unittest))
}

fn assert_truthiness(test: &Expr) -> Option<(&Expr, bool)> {
    match test {
        Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::Not => {
            Some((unary.operand.as_ref(), false))
        }
        Expr::Compare(compare) => {
            let ([ast::CmpOp::Is], [right]) =
                (compare.ops.as_slice(), compare.comparators.as_slice())
            else {
                return None;
            };
            identity_with_bool(compare.left.as_ref(), right)
        }
        Expr::Call(_) => Some((test, true)),
        _ => None,
    }
}

fn unittest_truthiness(expression: &Expr) -> Option<(&Expr, bool)> {
    let Expr::Call(call) = expression else {
        return None;
    };
    let Expr::Attribute(attribute) = call.func.as_ref() else {
        return None;
    };
    if !matches!(attribute.value.as_ref(), Expr::Name(receiver) if receiver.id.as_str() == "self") {
        return None;
    }
    match (attribute.attr.as_str(), call.args.as_slice()) {
        ("assertTrue", [inner, ..]) => Some((inner, true)),
        ("assertFalse", [inner, ..]) => Some((inner, false)),
        ("assertIs", [first, second, ..]) => identity_with_bool(first, second),
        _ => None,
    }
}

/// `call is True` / `False is call`: the call and the literal it must be.
fn identity_with_bool<'e>(left: &'e Expr, right: &'e Expr) -> Option<(&'e Expr, bool)> {
    let literal = |expr: &Expr| match expr {
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Bool(value),
            ..
        }) => Some(*value),
        _ => None,
    };
    match (literal(left), literal(right)) {
        (None, Some(value)) => Some((left, value)),
        (Some(value), None) => Some((right, value)),
        _ => None,
    }
}

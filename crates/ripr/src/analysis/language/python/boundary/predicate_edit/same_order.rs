//! A comparison operator changed to another one, where every test input gives
//! both the same answer (#20411).
//!
//! ```python
//! def f(n):
//!     if n <= 1:          # edit: n == 1
//!         return "one"
//!     return "many"
//! ```
//!
//! `f(1)` and `f(2)` take the same branch on both lines; only an input below 1
//! does not. The compared names are parameters the function never rebinds, so
//! each test call fixes the answer wherever the line runs and however often.
//! The rule only withholds credit: one input that tells the operators apart,
//! or one it cannot read, leaves the finding to the other rules.

use super::observed_arguments;
use crate::analysis::language::python as py;
use crate::domain::OwnerKind;
use py::PythonOwner;
use py::boundary::{
    BoundaryActivation, CallRow, PythonBoundaryEvidence, candidate_call_rows, resolve_operand,
    unrebound_constants,
};
use py::imported_call_operator::same_expression;
use py::module_constants::PythonModuleConstant;
use py::related_tests::PythonRelatedCandidate;
use rustpython_parser::ast::{CmpOp, Constant, Expr};

/// One comparison whose operator the edit changed.
struct OperatorEdit {
    left: String,
    old: &'static str,
    new: &'static str,
    right: String,
}

pub(in crate::analysis::language::python) fn evidence(
    (new, old): (&str, &str),
    owner: &PythonOwner,
    owners: &[PythonOwner],
    candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonBoundaryEvidence> {
    let edit = operator_edit(old, new)?;
    let region = region(&edit)?;
    // An implicit call (`__eq__`, `__call__`) or a wrapper passes values that
    // no test row spells.
    let method = match owner.owner_kind {
        Some(OwnerKind::Function) if owner.class_path.is_empty() => false,
        Some(OwnerKind::Method) => true,
        _ => return None,
    };
    if owner.name.starts_with("__")
        || !owner.decorators.is_empty()
        || owner.term_facts.runs_beyond_test_calls()
    {
        return None;
    }
    // A module elsewhere may write the constant too (`demo.LIMIT = 2`).
    let mut constants = unrebound_constants(owner, candidates);
    let module = owners
        .iter()
        .find(|module| module.is_module_owner() && module.file == owner.file);
    constants.retain(|constant| {
        module.is_some_and(|module| {
            !module
                .foreign_writes
                .may_rebind(&constant.name, &owner.file)
        })
    });
    if ![&edit.left, &edit.right]
        .into_iter()
        .all(|operand| fixed_by_the_call(operand, owner, &constants))
    {
        return None;
    }
    // Every related test counts, also one with a weak assertion: it may be the
    // one that notices.
    let mut rows = Vec::new();
    for candidate in candidates {
        let (read, gaps, _) = candidate_call_rows(
            owner,
            &constants,
            candidate,
            method,
            usize::from(method),
            false,
            None,
        );
        if gaps {
            return None;
        }
        rows.extend(read);
    }
    if rows.is_empty()
        || !rows
            .iter()
            .all(|row| same_answer(&edit, row, &constants) == Some(true))
    {
        return None;
    }
    Some(PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        discriminator: Some(region),
        observed_calls: Default::default(),
        observed_values: observed_arguments(&rows),
        reason: format!(
            "Every related call gives `{left} {old} {right}` and `{left} {new} {right}` the same answer, so no observed input tells the two apart",
            left = edit.left,
            old = edit.old,
            new = edit.new,
            right = edit.right,
        ),
    })
}

/// Whether a test call alone decides the operand's value: a literal, a module
/// constant, or a parameter that the body never binds.
fn fixed_by_the_call(
    operand: &str,
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
) -> bool {
    let constant = constants.iter().any(|known| known.name == operand);
    if owner.parameters.iter().any(|known| known.name == operand) {
        return !constant && owner.term_facts.is_stable_parameter(operand);
    }
    if constant {
        return owner.term_facts.body_binding_count(operand) == Some(0);
    }
    py::boundary::literal_value(operand).is_some()
}

fn same_answer(
    edit: &OperatorEdit,
    row: &CallRow,
    constants: &[PythonModuleConstant],
) -> Option<bool> {
    let left = resolve_operand(&edit.left, row, constants)?;
    let right = resolve_operand(&edit.right, row, constants)?;
    let holds = |operator| py::connective_swap::compare(&left, operator, &right);
    Some(holds(edit.old)? == holds(edit.new)?)
}

/// The inputs on which the two operators disagree, as a condition on the
/// operands. `None` where that is equality alone, which the boundary rule
/// reads, or everything but equality.
fn region(edit: &OperatorEdit) -> Option<String> {
    let truth = |operator: &str| match operator {
        "==" => Some([false, true, false]),
        "!=" => Some([true, false, true]),
        "<" => Some([true, false, false]),
        "<=" => Some([true, true, false]),
        ">" => Some([false, false, true]),
        ">=" => Some([false, true, true]),
        _ => None,
    };
    let (old, new) = (truth(edit.old)?, truth(edit.new)?);
    let operator = match [old[0] != new[0], old[1] != new[1], old[2] != new[2]] {
        [true, false, false] => "<",
        [false, false, true] => ">",
        [true, true, false] => "<=",
        [false, true, true] => ">=",
        _ => return None,
    };
    Some(format!("{} {operator} {}", edit.left, edit.right))
}

pub(in crate::analysis::language::python) fn region_for_header(
    old_line: &str,
    new_line: &str,
) -> Option<String> {
    operator_edit(old_line, new_line).and_then(|edit| region(&edit))
}

/// The one comparison whose operator differs between two conditions that are
/// otherwise spelled the same.
fn operator_edit(old: &str, new: &str) -> Option<OperatorEdit> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    if old.get(..indent(old)) != new.get(..indent(new)) {
        return None;
    }
    let ((old_kind, old), (new_kind, new)) = (condition(old)?, condition(new)?);
    // `if n <= 1:` changed to `while n == 1:` changes more than the operator.
    if old_kind != new_kind {
        return None;
    }
    let parse = py::approx_band::parse_expression;
    differing(&parse(old)?, &parse(new)?)
}

/// The keyword and the condition of an `if`, `elif` or `while` header, or of a
/// `return`.
fn condition(line: &str) -> Option<(&str, &str)> {
    let line = py::truthiness_swap::strip_trailing_comment(line).trim();
    let (keyword, rest) = line.split_once(' ')?;
    match keyword {
        // A continued line holds only a part of the value.
        "return" => (!rest.ends_with('\\')).then_some((keyword, rest)),
        "if" | "elif" | "while" => Some((keyword, rest.strip_suffix(':')?)),
        _ => None,
    }
}

fn differing(old: &Expr, new: &Expr) -> Option<OperatorEdit> {
    match (old, new) {
        (Expr::BoolOp(old), Expr::BoolOp(new)) => {
            if old.op != new.op || old.values.len() != new.values.len() {
                return None;
            }
            let mut changed = old
                .values
                .iter()
                .zip(&new.values)
                .filter(|(old, new)| !same_expression(old, new));
            let (old, new) = changed.next()?;
            if changed.next().is_some() {
                return None;
            }
            differing(old, new)
        }
        (Expr::UnaryOp(old), Expr::UnaryOp(new)) if old.op == new.op => {
            differing(&old.operand, &new.operand)
        }
        (Expr::Compare(old), Expr::Compare(new)) => {
            let ([old_op], [new_op]) = (old.ops.as_slice(), new.ops.as_slice()) else {
                return None;
            };
            let ([old_right], [new_right]) =
                (old.comparators.as_slice(), new.comparators.as_slice())
            else {
                return None;
            };
            let (left, right) = (operand(&old.left)?, operand(old_right)?);
            if left != operand(&new.left)? || right != operand(new_right)? {
                return None;
            }
            Some(OperatorEdit {
                left,
                old: symbol(old_op)?,
                new: symbol(new_op)?,
                right,
            })
        }
        _ => None,
    }
}

/// A name, or a scalar literal in the spelling the row reader compares.
fn operand(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Constant(constant) => match constant.value {
            Constant::Float(value) => value.is_finite().then(|| value.to_string()),
            _ => py::doctest_eval::literal(expr)?.repr(),
        },
        _ => py::doctest_eval::literal(expr)?.repr(),
    }
}

fn symbol(operator: &CmpOp) -> Option<&'static str> {
    Some(match operator {
        CmpOp::Eq => "==",
        CmpOp::NotEq => "!=",
        CmpOp::Lt => "<",
        CmpOp::LtE => "<=",
        CmpOp::Gt => ">",
        CmpOp::GtE => ">=",
        _ => return None,
    })
}

#[cfg(test)]
mod tests;

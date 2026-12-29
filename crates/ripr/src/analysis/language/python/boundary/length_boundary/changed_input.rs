//! Compare the same test call at the two versions of a length guard (#22360).
//! A changed producer can cancel a changed threshold, or make a call a witness
//! even though applying both comparisons to the new length says otherwise.

use super::{
    BoundaryActivation, CallRow, LengthGuard, LengthTest, ObservedCalls, PythonAssertionFocus,
    PythonBoundaryEvidence, PythonOwner, PythonRelatedCandidate, ValueContext, ValueFact,
    below_docstring, discarded_call, expects_an_exception, header_condition, integer, passes_none,
    row_length, strong_owner_call_rows_detail, unrebound_constants,
};
use crate::analysis::language::python as py;
use py::boundary::PreviousLength;
use py::boundary::predicate_edit::equality_order::{Pin, equal, pinned_value};
use py::doctest_eval::{Value, literal};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};

/// Only a single leading suffix assignment immediately followed by this
/// condition. The base must be a parameter. No filter, stride or upper bound.
pub(super) fn suffix<'a>(
    function: &'a ast::StmtFunctionDef,
    condition: &Expr,
    name: &str,
) -> Option<(&'a str, usize)> {
    let [Stmt::Assign(assign), Stmt::If(guard), ..] = below_docstring(&function.body) else {
        return None;
    };
    let ([Expr::Name(target)], Expr::Subscript(read)) =
        (assign.targets.as_slice(), assign.value.as_ref())
    else {
        return None;
    };
    let (Expr::Name(base), Expr::Slice(slice)) = (read.value.as_ref(), read.slice.as_ref()) else {
        return None;
    };
    if target.id.as_str() != name
        || guard.test.range() != condition.range()
        || slice.step.is_some()
        || slice.upper.is_some()
    {
        return None;
    }
    Some((base.id.as_str(), integer(slice.lower.as_deref()?)?))
}

/// A changed input can create a newly observed branch switch. Credit it only
/// when an exact assertion distinguishes the two selected literal returns.
pub(super) fn returns(function: &ast::StmtFunctionDef, condition: &Expr) -> Option<[Value; 2]> {
    let (guard, otherwise) = match function.body.as_slice() {
        [.., Stmt::If(guard), other] if guard.orelse.is_empty() => (guard, other),
        [.., Stmt::If(guard)] => {
            let [other] = guard.orelse.as_slice() else {
                return None;
            };
            (guard, other)
        }
        _ => return None,
    };
    let ([Stmt::Return(yes)], Stmt::Return(no)) = (guard.body.as_slice(), otherwise) else {
        return None;
    };
    if guard.test.range() != condition.range() {
        return None;
    }
    Some([
        literal(no.value.as_deref()?)?,
        literal(yes.value.as_deref()?)?,
    ])
}

impl LengthGuard {
    fn measured(&self, row: &CallRow) -> Option<usize> {
        if self.may_raise_on_fill && passes_none(row, &self.parameter) {
            return None;
        }
        let length = row_length(row, &self.parameter, self.length_of_none)?
            .saturating_sub(self.suffix_start.unwrap_or(0));
        self.reached(length).then_some(length)
    }

    fn passes(&self, length: usize, expected: &Value) -> Option<bool> {
        let branch = self.new.holds(length)?;
        equal(&self.returns.as_ref()?[usize::from(branch)], expected)
    }
}

pub(super) fn evidence(
    (old_line, line): (&str, &str),
    previous: PreviousLength<'_>,
    owner: &PythonOwner,
    current: Option<&LengthGuard>,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    // If either producer cannot be read, still recognize the paired headers.
    // Falling through would let an ordinary oracle borrow the other length.
    let old = LengthTest::read(&header_condition(old_line)?).filter(LengthTest::is_relational)?;
    let new = LengthTest::read(&header_condition(line)?).filter(LengthTest::is_relational)?;
    if old.name != new.name {
        return None;
    }
    let mut result = PythonBoundaryEvidence {
        activation: BoundaryActivation::UnplacedOperand,
        observed_calls: ObservedCalls::default(),
        discriminator: None,
        observed_values: Vec::new(),
        reason: format!(
            "Static evidence cannot establish the length of `{}` at both conditions for the same test call",
            new.name
        ),
    };
    let before = previous
        .owner
        .zip(previous.source)
        .filter(|(prior, _)| {
            prior.qualified_name == owner.qualified_name
                && prior.owner_kind == owner.owner_kind
                && prior.parameters == owner.parameters
                && prior.decorators == owner.decorators
        })
        .and_then(|(prior, source)| LengthGuard::read(old_line, None, prior, source, true));
    let (Some(before), Some(after)) = (before, current) else {
        return Some(result);
    };
    if before.parameter != after.parameter {
        return Some(result);
    }
    if before.suffix_start.is_none()
        && after.suffix_start.is_none()
        && before.length_of_none == after.length_of_none
        && before.earlier == after.earlier
        && before.may_raise_first == after.may_raise_first
        && before.may_raise_on_fill == after.may_raise_on_fill
    {
        // Same length and path on both versions. Preserve the ordinary
        // reader's named missing lengths and its existing call shapes.
        return None;
    }

    let constants = unrebound_constants(owner, candidates);
    let detail = strong_owner_call_rows_detail(owner, &constants, candidates, focus, false);
    let rows = &detail.rows;
    let lengths = |row: &CallRow| {
        if (before.may_raise_first || after.may_raise_first)
            && expects_an_exception(row, candidates)
            || discarded_call::result_is_discarded(row, candidates)
        {
            return None;
        }
        before.measured(row).zip(after.measured(row))
    };
    let pin = |row: &CallRow, (a, b)| {
        let (test, expected) = pinned_value(owner, candidates, focus, row, Pin::ChangedLength)?;
        Some((
            test,
            before.passes(a, &expected)?,
            after.passes(b, &expected)?,
        ))
    };
    let mut switched = false;
    for row in rows {
        let Some((a, b)) = lengths(row) else { continue };
        result.observed_values.push(ValueFact {
            file: Some(row.file.clone()),
            line: row.line,
            text: row.text.clone(),
            value: format!("len({}) = {a} before, {b} after", new.name),
            context: ValueContext::FunctionArgument,
        });
        if before.new.holds(a) == after.new.holds(b) {
            continue;
        }
        switched = true;
        let Some((test, old_passes, new_passes)) = pin(row, (a, b)) else {
            continue;
        };
        if old_passes == new_passes {
            continue;
        }
        let single = |line| {
            let mut same = rows.iter().filter(|r| r.file == row.file && r.line == line);
            let first = same.next()?;
            same.next().is_none().then_some(first)
        };
        let sibling_passes = |line| {
            let Some(sibling) = single(line) else {
                return false;
            };
            lengths(sibling)
                .and_then(|pair| pin(sibling, pair))
                .is_some_and(|(_, a, b)| if old_passes { a } else { b })
        };
        if single(row.line).is_some()
            && py::range_activation::closed_test_body(
                owner,
                test,
                row,
                rows,
                (test.framework == py::PythonFramework::Unittest).then_some("assertEqual"),
                |_| false,
                sibling_passes,
            )
        {
            result
                .observed_calls
                .record(&row.file, row.line, Some(&row.text));
            result.activation = BoundaryActivation::Observed;
        }
    }
    crate::analysis::classify::sort_value_facts(&mut result.observed_values);
    if !result.observed_values.is_empty() {
        result.reason = if result.activation == BoundaryActivation::Observed {
            "An exact return assertion distinguishes the two branches using each version's length"
                .into()
        } else {
            result.activation = BoundaryActivation::Missing;
            if switched {
                "The branch changes, but static evidence cannot show an exact return assertion that distinguishes the two results".into()
            } else {
                "For every call placed on both versions, each condition gives the same result using its own length".into()
            }
        };
    }
    Some(result)
}

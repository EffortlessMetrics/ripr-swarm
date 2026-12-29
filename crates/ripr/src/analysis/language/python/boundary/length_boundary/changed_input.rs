//! Compare the same test call at the two versions of a length guard (#22360).
//! A changed producer can cancel a changed threshold, or make a call a witness
//! even though applying both comparisons to the new length says otherwise.

use super::{
    BoundaryActivation, CallRow, LengthGuard, LengthTest, ObservedCalls, PythonAssertionFocus,
    PythonBoundaryEvidence, PythonOwner, PythonRelatedCandidate, ValueContext, ValueFact,
    below_docstring, discarded_call, expects_an_exception, header_condition, integer, passes_none,
    row_length, unrebound_constants,
};
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::language::python as py;
use py::boundary::predicate_edit::equality_order::{Pin, equal, pinned_value};
use py::boundary::{PreviousLength, strong_owner_call_rows_as_written};
use py::doctest_eval::{Value, literal};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};

fn length_header(line: &str) -> Option<String> {
    if !line.contains("len") || !line.contains(['<', '>']) {
        return None;
    }
    LengthTest::read(&header_condition(line)?)
        .filter(LengthTest::is_relational)
        .map(|test| test.name)
}

impl<'a> PreviousLength<'a> {
    /// Only an aligned old header supplies evidence. In an uneven rewrite
    /// two old conditions can tie for the best match. A removed comparison
    /// of the same name in the same run and owner then prevents reading the
    /// new one as an insertion, without guessing which line it replaced.
    pub(in crate::analysis::language::python) fn by_line(
        changed: &ChangedFile,
        pairs: &BTreeMap<usize, &ChangedLine>,
        (owners, prior): (&'a [PythonOwner], &'a [PythonOwner]),
        source: Option<&'a str>,
    ) -> BTreeMap<usize, Self> {
        if changed.removed_lines.is_empty()
            || (changed.added_lines.len() == 1 && changed.removed_lines.len() == 1)
        {
            return BTreeMap::new();
        }
        let old_owner = |line| py::owner_for_changed_line(&changed.path, line, prior);
        let removed = std::cell::LazyCell::new(|| {
            let headers = changed
                .removed_lines
                .iter()
                .filter_map(|old| {
                    let name = length_header(&old.text)?;
                    Some((
                        old.new_side_line,
                        old_owner(old.line)?.qualified_name.as_str(),
                        name,
                    ))
                })
                .collect::<BTreeSet<_>>();
            (changed.added_run_starts(), headers)
        });
        changed
            .added_lines
            .iter()
            .filter_map(|added| {
                let name = length_header(&added.text)?;
                let owner = if let Some(old) = pairs
                    .get(&added.line)
                    .filter(|old| length_header(&old.text).as_ref() == Some(&name))
                {
                    old_owner(old.line)
                } else {
                    let (starts, headers) = &*removed;
                    let start = *starts.get(&added.line)?;
                    let current = py::owner_for_changed_line(&changed.path, added.line, owners)?;
                    if !headers.contains(&(start, current.qualified_name.as_str(), name)) {
                        return None;
                    }
                    None
                };
                Some((
                    added.line,
                    Self {
                        owner,
                        owners,
                        source,
                    },
                ))
            })
            .collect()
    }
}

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
    (old_line, line): (Option<&str>, &str),
    previous: PreviousLength<'_>,
    (owner, source): (&PythonOwner, &str),
    current: Option<&LengthGuard>,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    // If either producer cannot be read, still recognize the paired headers.
    // Falling through would let an ordinary oracle borrow the other length.
    let name = length_header(line)?;
    let mut result = PythonBoundaryEvidence {
        activation: BoundaryActivation::UnplacedOperand,
        observed_calls: ObservedCalls::default(),
        discriminator: None,
        observed_values: Vec::new(),
        reason: format!(
            "Static evidence cannot establish the length of `{name}` at both conditions for the same test call"
        ),
    };
    let Some((prior, old_source)) = previous.owner.zip(previous.source).filter(|(prior, _)| {
        prior.qualified_name == owner.qualified_name
            && prior.class_path == owner.class_path
            && prior.owner_kind == owner.owner_kind
            && prior.parameters == owner.parameters
            && prior.decorators == owner.decorators
    }) else {
        return Some(result);
    };
    let before = old_line.and_then(|old| LengthGuard::read(old, None, prior, old_source, true));
    let (Some(before), Some(after)) = (before, current) else {
        return Some(result);
    };
    if before.parameter != after.parameter {
        return Some(result);
    }
    if before.suffix_start == after.suffix_start
        && before.length_of_none == after.length_of_none
        && before.earlier == after.earlier
        && before.may_raise_first == after.may_raise_first
        && before.may_raise_on_fill == after.may_raise_on_fill
    {
        // Same length and path on both versions. Preserve the ordinary
        // reader's named missing lengths and its existing call shapes.
        return None;
    }

    // A helper can replace a default, the callable or a builtin. Use
    // the same binding checks as an added flag on both versions.
    let intact = |function, text| {
        !py::module_value::mentions_reflection(text)
            && super::added_flag::intact_bindings(
                (function, previous.owners),
                text,
                &["len", "list", "tuple", "sorted"],
            )
            .is_some()
    };
    if !intact(prior, old_source) || !intact(owner, source) {
        return Some(result);
    }
    let constants = unrebound_constants(owner, candidates);
    let (rows, _) = strong_owner_call_rows_as_written(owner, &constants, candidates, focus);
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
    for row in &rows {
        let Some((a, b)) = lengths(row) else { continue };
        let Some((test, old_passes, new_passes)) = pin(row, (a, b)) else {
            continue;
        };
        let single = |line| {
            let mut same = rows.iter().filter(|r| r.file == row.file && r.line == line);
            let first = same.next()?;
            same.next().is_none().then_some(first)
        };
        // The full test must pass on one version. Earlier assertions have
        // to pass on both for this same call to reach both conditions.
        let passes_test = |before_edit| {
            py::range_activation::closed_test_body(
                owner,
                test,
                row,
                &rows,
                (test.framework == py::PythonFramework::Unittest).then_some("assertEqual"),
                |_| false,
                |line| {
                    let Some(sibling) = single(line) else {
                        return false;
                    };
                    lengths(sibling)
                        .and_then(|pair| pin(sibling, pair))
                        .is_some_and(|(_, old, new)| {
                            if line < row.line {
                                old && new
                            } else if before_edit {
                                old
                            } else {
                                new
                            }
                        })
                },
            )
        };
        if single(row.line).is_none()
            || !(old_passes && passes_test(true) || new_passes && passes_test(false))
        {
            continue;
        }
        result.observed_values.push(ValueFact {
            file: Some(row.file.clone()),
            line: row.line,
            text: row.text.clone(),
            value: format!("len({name}) = {a} before, {b} after"),
            context: ValueContext::FunctionArgument,
        });
        if before.new.holds(a) == after.new.holds(b) {
            continue;
        }
        switched = true;
        if old_passes != new_passes {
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

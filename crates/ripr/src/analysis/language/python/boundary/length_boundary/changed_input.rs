//! Compare the same test call at the two versions of a length guard (#22360).
//! A changed producer can cancel a changed threshold, or make a call a witness
//! even though applying both comparisons to the new length says otherwise.

use super::{
    BoundaryActivation, CallRow, LengthGuard, LengthTest, ObservedCalls, PythonAssertionFocus,
    PythonBoundaryEvidence, PythonOwner, PythonRelatedCandidate, ValueContext, ValueFact,
    below_docstring, discarded_call, header_condition, integer, passes_none, row_length,
    unrebound_constants,
};
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::language::python as py;
use py::boundary::predicate_edit::equality_order::{Pin, equal, pinned_value};
use py::boundary::{PreviousLength, strong_owner_call_rows_as_written};
use py::doctest_eval::{Value, literal};
use py::module_value::{ForeignIndex, ForeignWrites};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

fn length_header(line: &str) -> Option<String> {
    if !line.contains("len") || !line.contains(['<', '>']) {
        return None;
    }
    LengthTest::read(&header_condition(line)?)
        .filter(LengthTest::is_relational)
        .map(|test| test.name)
}

impl PreviousLength<'_> {
    pub(in crate::analysis::language::python) fn may_pair(file: &ChangedFile, text: &str) -> bool {
        text.contains("len")
            && text.contains(['<', '>'])
            && !file.removed_lines.is_empty()
            && (file.removed_lines.len() > 1 || file.added_lines.len() > 1)
    }

    /// The current workspace cannot see a helper's removed write to the
    /// function, its defaults or a builtin. Index just the changed modules
    /// as they were before the edit, once per diff. Use the already capped
    /// sources and the same binding rules as for the current workspace.
    pub(in crate::analysis::language::python) fn earlier_writes(
        files: &[&ChangedFile],
        sources: &HashMap<PathBuf, String>,
    ) -> BTreeMap<PathBuf, ForeignWrites> {
        if files.len() < 2 {
            return BTreeMap::new();
        }
        let mut guards = files
            .iter()
            .filter(|file| {
                file.added_lines.iter().any(|line| {
                    Self::may_pair(file, &line.text) && length_header(&line.text).is_some()
                })
            })
            .peekable();
        if guards.peek().is_none() {
            return BTreeMap::new();
        }
        let earlier: Vec<_> = files
            .iter()
            .filter_map(|file| {
                let source = sources.get(&file.path)?;
                Some((file.path.as_path(), reconstruct_old_source(source, file)?))
            })
            .collect();
        let prior = BTreeMap::new();
        let index = ForeignIndex::build_with_prior(
            earlier.iter().map(|(file, text)| (*file, text.as_str())),
            earlier.len() != files.len(),
            &prior,
        );
        guards
            .map(|file| (file.path.clone(), index.excluding(&file.path)))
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

/// A print may read an earlier local count. A later or conditional
/// assignment cannot establish it. The prefix check validates the RHS.
pub(super) fn assigned_before(function: &ast::StmtFunctionDef, report: &Expr, name: &str) -> bool {
    function
        .body
        .iter()
        .take_while(|stmt| stmt.range().end() < report.range().start())
        .any(|stmt| {
            let Stmt::Assign(assign) = stmt else {
                return false;
            };
            matches!(assign.targets.as_slice(), [Expr::Name(target)] if target.id.as_str() == name)
        })
}

fn terminal(function: &ast::StmtFunctionDef) -> Option<(&ast::StmtIf, &Stmt)> {
    match function.body.as_slice() {
        [.., Stmt::If(guard), other @ Stmt::Return(_)] if guard.orelse.is_empty() => {
            Some((guard, other))
        }
        [.., Stmt::If(guard)] => {
            let [other] = guard.orelse.as_slice() else {
                return None;
            };
            Some((guard, other))
        }
        _ => None,
    }
}

/// In an uneven rewrite two old lines may tie in the diff matcher. Git
/// can also keep the old header as context in a different function. Only
/// look at the terminal condition in the same unique owner. Never
/// use another function's copy of the header or an arbitrary earlier test.
fn prior_terminal<'a>(
    owners: &'a [PythonOwner],
    source: &'a str,
    owner: &PythonOwner,
) -> Option<(&'a PythonOwner, &'a str)> {
    let mut matches = owners
        .iter()
        .filter(|old| old.qualified_name == owner.qualified_name);
    let (Some(prior), None) = (matches.next(), matches.next()) else {
        return None;
    };
    let module = py::module_parse::parse_module_shared(&prior.file, source).ok()?;
    let ast::Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let function = super::owner_function(&module.body, source, prior)?;
    let (guard, _) = terminal(function)?;
    Some((
        prior,
        source
            .get(usize::from(guard.range.start())..)?
            .lines()
            .next()?,
    ))
}

/// A changed input can create a newly observed branch switch. Credit it only
/// when an exact assertion distinguishes the two selected literal returns.
pub(super) fn returns(function: &ast::StmtFunctionDef, condition: &Expr) -> Option<[Value; 2]> {
    let (guard, otherwise) = terminal(function)?;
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
        if self.sorts {
            // A list of mixed strings and numbers can fail before len.
            // Check the literal display, without trying to run the sort.
            let items = row.elements.get(&self.parameter)?;
            if items.len() != *row.lengths.get(&self.parameter)?
                || !(items.iter().all(|s| s.parse::<i64>().is_ok())
                    || items
                        .iter()
                        .all(|s| super::python_string_literal_value(s).is_some()))
            {
                return None;
            }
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

// A runner may collect a replacement that never calls the owner. Only
// the changed-length reader needs this extra method-identity check.
fn may_replace_test_body(test: &py::PythonTest) -> bool {
    let bindings = &test.constant_rebinding;
    py::test_activation::has_wrapping_decorator(test)
        || bindings.class_may_replace_methods
        || test.collected_from.is_some()
        || (test.qualified_name.contains('.') && bindings.assigns_attribute(&test.name))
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
    let paired = previous.line.is_some();
    let direct = old_line.and_then(length_header).as_ref() == Some(&name);
    if paired && !direct {
        return None;
    }
    let Some(old_source) = previous.source else {
        return direct.then_some(result);
    };
    let (prior, header) = if let Some(position) = previous.line {
        let Some(prior) = py::owner_for_changed_line(&owner.file, position, previous.prior) else {
            return Some(result);
        };
        (prior, old_line?)
    } else {
        // A genuine insertion keeps its usual rule. Only pair the same
        // terminal comparison when the former one has left this owner.
        let (prior, header) = prior_terminal(previous.prior, old_source, owner)?;
        if length_header(header)? != name
            || source
                .lines()
                .skip(owner.start_line)
                .take(owner.end_line.saturating_sub(owner.start_line))
                .any(|text| text.trim() == header.trim())
        {
            return None;
        }
        (prior, header)
    };
    if prior.qualified_name != owner.qualified_name
        || prior.class_path != owner.class_path
        || prior.owner_kind != owner.owner_kind
        || prior.parameters != owner.parameters
        // Computed decorators have source ranges but may have no name.
        || prior.decorator_lines.is_some()
        || owner.decorator_lines.is_some()
    {
        return Some(result);
    }
    let before = LengthGuard::read(header, None, prior, old_source, true);
    let (Some(before), Some(after)) = (before, current) else {
        return Some(result);
    };
    // An index read or a computed comprehension can fail before the
    // comparison. A single leading sort is checked against each call.
    if before.parameter != after.parameter
        || before.may_raise_first && !before.sorts
        || after.may_raise_first && !after.sorts
    {
        return Some(result);
    }
    // Establish both bindings even for a supposedly length-preserving
    // copy. An imported helper may replace `tuple` with a different call.
    let intact = |function, text, earlier| {
        !py::module_value::mentions_reflection(text)
            && super::added_flag::intact_bindings(
                (function, previous.owners),
                text,
                &["len", "list", "tuple", "sorted", "str", "print"],
                earlier,
            )
            .is_some()
    };
    if !intact(prior, old_source, previous.earlier_writes) || !intact(owner, source, None) {
        return Some(result);
    }
    // A changed copy may keep the same length. The ordinary reader can
    // then retain its exact gap, unless opposite branches can give the
    // same literal result or the diff had no aligned old comparison.
    let masked = before
        .returns
        .as_ref()
        .zip(after.returns.as_ref())
        .is_some_and(|(old, new)| {
            equal(&old[0], &new[1]) == Some(true) || equal(&old[1], &new[0]) == Some(true)
        });
    if paired
        && !masked
        && !before.sorts
        && !after.sorts
        && !candidates.iter().any(|c| may_replace_test_body(c.test))
        && before.suffix_start == after.suffix_start
        && before.length_of_none == after.length_of_none
        && before.earlier == after.earlier
        && before.may_raise_on_fill == after.may_raise_on_fill
    {
        return None;
    }

    let constants = unrebound_constants(owner, candidates);
    let (rows, _) = strong_owner_call_rows_as_written(owner, &constants, candidates, focus);
    let lengths = |row: &CallRow| {
        if discarded_call::result_is_discarded(row, candidates) {
            return None;
        }
        before.measured(row).zip(after.measured(row))
    };
    let pin = |row: &CallRow, (a, b)| {
        let (test, expected) = pinned_value(owner, candidates, focus, row, Pin::ChangedLength)?;
        if may_replace_test_body(test) {
            return None;
        }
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

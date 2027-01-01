//! A changed comparison after a skipped rebinding, or an added comparison in an
//! `and`, can be tested directly on each strong call's scalar argument values.
//! A condition of several tests, an identity test with `None` or a truthiness
//! test is evaluated whole for each call (`condition_truth.rs`, #20393).

use super::{
    BoundaryActivation, CallRow, PythonAssertionFocus, PythonBoundaryEvidence, PythonOwner,
    PythonRelatedCandidate, PythonTest, ValueContext, ValueFact, candidate_call_rows,
    literal_value, strong_candidates, strong_owner_call_rows_with_gaps, unrebound_constants,
};
use crate::analysis::language::python::{
    connective_swap, expr_full_name, fixtures::is_literal_argument, guard_activation, guard_atoms,
    module_constants::visit_exprs_in_statements, source_facts, source_utils::test_body,
    truthiness_swap,
};
use rustpython_parser::ast::{Expr, Mod, Ranged, Stmt};
use std::collections::BTreeSet;

mod condition_truth;
pub(super) mod equality_order;
#[cfg(test)]
mod observed_call_tests;
pub(in crate::analysis::language::python) mod same_order;

#[derive(Clone, Copy)]
struct Comparison<'a> {
    left: &'a str,
    op: &'a str,
    right: &'a str,
}

impl<'a> Comparison<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let (at, len) = guard_activation::comparison_operator(text)?;
        let simple = |s: &str| {
            crate::analysis::language::python::static_limits::is_simple_python_identifier(s)
                || literal_value(s).is_some()
        };
        if !simple(text[..at].trim()) || !simple(text[at + len..].trim()) {
            return None;
        }
        Some(Self {
            left: text[..at].trim(),
            op: &text[at..at + len],
            right: text[at + len..].trim(),
        })
    }

    fn holds(&self, row: &CallRow) -> Option<bool> {
        let value = |operand: &str| {
            row.bindings
                .get(operand)
                .map(|binding| binding.value.clone())
                .or_else(|| literal_value(operand))
        };
        connective_swap::compare(&value(self.left)?, self.op, &value(self.right)?)
    }
}

pub(in crate::analysis::language::python) fn if_condition(line: &str) -> Option<&str> {
    line.trim()
        .strip_prefix("if ")?
        .strip_suffix(':')
        .map(str::trim)
}

/// [`if_condition`] that also reads an `elif` header.
pub(in crate::analysis::language::python) fn branch_condition(line: &str) -> Option<&str> {
    let line = line.trim();
    line.strip_prefix("if ")
        .or_else(|| line.strip_prefix("elif "))?
        .strip_suffix(':')
        .map(str::trim)
}

pub(in crate::analysis::language::python) fn comparison_evidence(
    edit: (usize, &str, &str),
    sole_line: bool,
    (owner, owners): (&PythonOwner, &[PythonOwner]),
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    run: super::super::constant_arithmetic::RunOwnersAndTests<'_>,
) -> Option<PythonBoundaryEvidence> {
    if sole_line
        && let Some(evidence) =
            equality_order::evidence(edit, (owner, owners), source, candidates, focus)
    {
        return Some(evidence);
    }
    same_result_gap(edit, owner, source, candidates, focus)
        .or_else(|| {
            sole_line
                .then(|| {
                    super::super::version_run::same_outcome_evidence(
                        edit, owner, source, candidates, focus, run,
                    )
                })
                .flatten()
        })
        .or_else(|| {
            sole_line
                .then(|| same_order::evidence((edit.1, edit.2), owner, owners, candidates))
                .flatten()
        })
}

/// A generic missing equality need not separate the edit (for example
/// changing == to <=). Retain advice beside a None pin only for a moved
/// threshold on an input the test can vary (#21964).
pub(in crate::analysis::language::python) fn moved_validator_input(
    (new, old): (&str, &str),
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
    all_tests: &[PythonTest],
) -> bool {
    let read = |line| if_condition(line).and_then(Comparison::parse);
    let (Some(new), Some(old)) = (read(new), read(old)) else {
        return false;
    };
    let Some(bound) = super::moved_bound::MovedBound::read(
        new.op,
        (new.left, new.right),
        old.op,
        (old.left, old.right),
    ) else {
        return false;
    };
    !bound.same_on_integers()
        && bound.splits(bound.separating_bound()) == Some(true)
        && owner.parameters.iter().any(|p| p.name == bound.variable)
        // The row reader removes numeric separators, so a parameter
        // spelled like "_1" can also look like the literal 1.
        && literal_value(&bound.variable).is_none()
        && literal_validator_calls(owner, candidates, all_tests, &bound)
}

/// A comment before the opening parenthesis can hide an entire call from
/// the argument scanner, even in another file importing the same function.
/// Require the parsed calls and the scanner to agree at each source offset.
fn literal_validator_calls(
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
    all_tests: &[PythonTest],
    bound: &super::moved_bound::MovedBound,
) -> bool {
    // A call can already fail the test by raising, even when its return
    // goes unread. Check all rows before the boundary reader's filtering.
    let constants = unrebound_constants(owner, candidates);
    let mut related = BTreeSet::new();
    for candidate in candidates.iter().filter(|c| c.relation.uses_oracle()) {
        let Some(rows) = super::owner_call_rows_for_candidate(owner, &constants, candidate) else {
            return false;
        };
        if rows.iter().any(|row| {
            row.bindings
                .get(&bound.variable)
                .and_then(|binding| bound.splits(&binding.value))
                != Some(false)
        }) {
            return false;
        }
        related.insert((&candidate.test.file, candidate.test.line));
    }
    for test in all_tests {
        let eligible = related.remove(&(&test.file, test.line));
        let names = if eligible {
            super::owner_call_names(owner, test, false)
        } else {
            super::owner_module_callees(test, owner)
        };
        if names.is_empty() {
            continue;
        }
        let mut offsets: BTreeSet<_> = names
            .iter()
            .flat_map(|name| super::call_arglists_with_offsets(&test.body_text, name, false))
            .map(|(offset, _)| offset)
            .collect();
        if eligible && offsets.is_empty() {
            return false;
        }
        let Some(body) = test_body(test) else {
            return false;
        };
        let mut placed = true;
        visit_exprs_in_statements(&body, &mut |expr| {
            if let Expr::Call(call) = expr
                && expr_full_name(&call.func).is_some_and(|name| names.contains(&name))
            {
                placed &= eligible
                    && offsets.remove(&usize::from(call.start()))
                    && call.args.iter().all(is_literal_argument)
                    && call
                        .keywords
                        .iter()
                        .all(|k| k.arg.is_some() && is_literal_argument(&k.value));
            }
        });
        if !placed || !offsets.is_empty() {
            return false;
        }
    }
    related.is_empty()
}

/// True when some call gives the old and the new comparison different results
/// while the new operands are unequal: that call already sees the edit away
/// from the boundary.
pub(super) fn splits_off_boundary(new: &str, old: Option<&str>, rows: &[CallRow]) -> bool {
    let comparison = |line| if_condition(line).and_then(Comparison::parse);
    let (Some(new), Some(old)) = (comparison(new), old.and_then(comparison)) else {
        return false;
    };
    let equal = Comparison { op: "==", ..new };
    rows.iter().any(|row| {
        equal.holds(row) == Some(false)
            && matches!((old.holds(row), new.holds(row)), (Some(a), Some(b)) if a != b)
    })
}

/// Return only an exclusion. A row which changes branch, or an unreadable
/// path or call, leaves the other oracle and boundary rules in charge.
fn same_result_gap(
    change: (usize, &str, &str),
    owner: &PythonOwner,
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    let constants = unrebound_constants(owner, candidates);
    let calls = strong_owner_call_rows_with_gaps(owner, &constants, candidates, focus);
    agreeing_gap(change, owner, calls, "strong related", |rows| {
        comparison_rows_agree(change, owner, source, rows)
    })
}

/// [`same_result_gap`] for a condition that became a comparison: `not n` to
/// `n <= 0` (#23015). The boundary rules place the calls on the new bound
/// only, and a call that sits there took the same branch before the edit.
/// The strong calls alone earned the credit, so they alone are read.
/// Where a test may also reach the owner another way (`paths_enumerated` is
/// false), the credit still goes, but no missing input is named.
pub(in crate::analysis::language::python) fn observed_call_gap(
    change: (usize, &str, &str),
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    owner_source: Option<&str>,
    paths_enumerated: impl FnOnce() -> bool,
) -> Option<PythonBoundaryEvidence> {
    let (_, new, old) = change;
    let (old, new) = (branch_condition(old)?, branch_condition(new)?);
    if Comparison::parse(old).is_some()
        || truthiness_swap::reached_indirectly_by(
            owner,
            strong_candidates(candidates, focus).into_iter(),
            &[],
        )
    {
        return None;
    }
    let constants = unrebound_constants(owner, candidates);
    let calls = strong_owner_call_rows_with_gaps(owner, &constants, candidates, focus);
    let holds_call_value = holds_call_value(owner, owner_source);
    let mut gap = agreeing_gap(change, owner, calls, "strong related", |rows| {
        condition_truth::rows_agree(old, new, holds_call_value, rows)
    })?;
    if !paths_enumerated() {
        gap.activation = BoundaryActivation::UnplacedOperand;
        gap.discriminator = None;
        gap.reason = format!(
            "Every direct test call takes the same branch with `{old}` and `{new}`; a test that runs `{}` through other code may pass another value",
            owner.name
        );
    }
    Some(gap)
}

/// [`same_result_gap`] for a condition the comparison and boundary rules do
/// not read: identity with `None`, truthiness, or several tests joined by
/// `and`/`or`, evaluated whole for each call (`condition_truth.rs`, #20393).
/// The caller asks only after those rules gave no evidence.
pub(in crate::analysis::language::python) fn whole_condition_gap(
    change: (usize, &str, &str),
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
    owner_source: Option<&str>,
) -> Option<PythonBoundaryEvidence> {
    let (_, new, old) = change;
    // The truthiness-swap rule read a plain swap already, and its refusals
    // (a rebound name, a doctest) stand. An input that no row holds, such as
    // the inner call of `pick(None, pick(0, 7))`, leaves the edit undecided.
    if truthiness_swap::is_truthiness_swap(branch_condition(old)?, branch_condition(new)?)
        || truthiness_swap::owner_reached_indirectly(owner, candidates, &[])
    {
        return None;
    }
    // Every related test counts, also one with a weak assertion
    // (`assert pick(0) != "many"`): it may be the one that notices.
    let constants = unrebound_constants(owner, candidates);
    let mut calls = (Vec::new(), false);
    for candidate in candidates {
        let (rows, gaps, _) =
            candidate_call_rows(owner, &constants, candidate, false, 0, false, None);
        calls.0.extend(rows);
        calls.1 |= gaps;
    }
    let holds_call_value = holds_call_value(owner, owner_source);
    agreeing_gap(change, owner, calls, "related", |rows| {
        condition_truth::rows_agree(
            branch_condition(old)?,
            branch_condition(new)?,
            holds_call_value,
            rows,
        )
    })
}

/// Whether a name still holds the value a call passed when the condition reads
/// it. `is_stable_parameter` gives up on any `for` or comprehension in the
/// body; neither changes the value unless a statement or a walrus binds the
/// name (#23015).
fn holds_call_value<'a>(
    owner: &'a PythonOwner,
    source: Option<&str>,
) -> impl Fn(&str) -> bool + use<'a> {
    let walrus = source.is_none_or(|source| {
        source
            .lines()
            .skip(owner.start_line.saturating_sub(1))
            .take(owner.end_line.saturating_sub(owner.start_line) + 1)
            .any(|line| line.contains(":="))
    });
    move |name| {
        owner.term_facts.is_stable_parameter(name)
            || !walrus && owner.term_facts.body_binding_count(name) == Some(0)
    }
}

/// The exclusion both readings share: a plain function, every one of `calls`
/// read (their rows, and whether some call gave none), and `agree` finding the
/// same result for each.
fn agreeing_gap(
    (_, new, old): (usize, &str, &str),
    owner: &PythonOwner,
    (rows, gaps): (Vec<CallRow>, bool),
    which: &str,
    agree: impl FnOnce(&[CallRow]) -> Option<()>,
) -> Option<PythonBoundaryEvidence> {
    let indentation = |line: &str| line.len() - line.trim_start().len();
    if new.get(..indentation(new)) != old.get(..indentation(old)) {
        return None;
    }
    // A direct call of a recursive or wrapped owner does not enumerate the
    // values with which its body actually evaluates the predicate.
    if owner.owner_kind != Some(crate::domain::OwnerKind::Function)
        || !owner.class_path.is_empty()
        || !owner.decorators.is_empty()
        || owner.term_facts.calls_own_name()
    {
        return None;
    }
    let old_condition = branch_condition(old)?;
    let new_condition = branch_condition(new)?;
    if rows.is_empty() || gaps {
        return None;
    }
    agree(&rows)?;
    let observed_values = observed_arguments(&rows);
    Some(PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        discriminator: Some(format!("({old_condition}) != ({new_condition})")),
        observed_calls: Default::default(),
        observed_values,
        reason: format!(
            "Every {which} call gives `{old_condition}` and `{new_condition}` the same truth value, so no observed input selects a different branch"
        ),
    })
}

/// The comparison reading of [`same_result_gap`]: `Some(())` when every row
/// gives the old and the new comparison the same result.
fn comparison_rows_agree(
    (line, new, old): (usize, &str, &str),
    owner: &PythonOwner,
    source: &str,
    rows: &[CallRow],
) -> Option<()> {
    let old_condition = if_condition(old)?;
    let new_condition = if_condition(new)?;
    // Only a new second conjunct, or the equality-to-order comparison on a
    // rebound operand. Ordinary comparison boundaries keep their own rules.
    if !old_condition.contains("==")
        || !(new_condition.contains(" and ")
            || new_condition.contains("<=")
            || new_condition.contains(">="))
    {
        return None;
    }
    let old_cmp = Comparison::parse(old_condition)?;
    let terms = guard_atoms::split_top_level(new_condition, " and ");
    let first = Comparison::parse(terms.first()?)?;
    let extra = match terms.as_slice() {
        [unchanged, added] if unchanged.trim() == old_condition && old_cmp.op == "==" => {
            let added = Comparison::parse(added)?;
            if !matches!(added.op, "==" | "!=") {
                return None;
            }
            Some(added)
        }
        [_] if old_cmp.op == "=="
            && matches!(first.op, "<=" | ">=")
            && old_cmp.left == first.left
            && old_cmp.right == first.right
            && [first.left, first.right].into_iter().any(|operand| {
                owner.parameters.iter().any(|p| p.name == operand)
                    && !owner.term_facts.is_stable_parameter(operand)
            }) =>
        {
            None
        }
        _ => return None,
    };
    let guards = match &extra {
        Some(added)
            if [old_cmp.left, old_cmp.right, added.left, added.right]
                .into_iter()
                .all(|operand| {
                    literal_value(operand).is_some()
                        || owner.term_facts.is_stable_parameter(operand)
                }) =>
        {
            Vec::new()
        }
        _ => preceding_guards(source, owner, line, new)?,
    };
    if extra.is_none() && guards.is_empty() {
        return None;
    }
    for row in rows {
        // Once an earlier arm runs, its body may overwrite any parameter.
        for guard in &guards {
            if Comparison::parse(guard)?.holds(row)? {
                return None;
            }
        }
        let old_result = old_cmp.holds(row)?;
        let first_result = first.holds(row)?;
        let new_result = match &extra {
            Some(added) => first_result && added.holds(row)?,
            None => first_result,
        };
        if old_result != new_result {
            return None;
        }
    }
    Some(())
}

pub(in crate::analysis::language::python) fn observed_arguments(
    rows: &[CallRow],
) -> Vec<ValueFact> {
    let mut observed_values = rows
        .iter()
        .flat_map(|row| {
            row.bindings
                .iter()
                .filter(|(_, binding)| !binding.from_default)
                .map(|(parameter, binding)| ValueFact {
                    file: Some(row.file.clone()),
                    line: row.line,
                    text: row.text.clone(),
                    value: format!("{parameter} = {}", binding.value),
                    context: ValueContext::FunctionArgument,
                })
        })
        .collect();
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    observed_values
}

/// Read only the straight-line prefix of a plain function up to the changed
/// header. Every preceding statement must be an `if` without an `else`.
/// Its body can bind names in any spelling: we use the original arguments
/// only when the whole body is skipped. The parsed prefix also rules out
/// loops, continuations and a same-spelled condition nested in another arm.
fn preceding_guards(
    source: &str,
    owner: &PythonOwner,
    line: usize,
    new: &str,
) -> Option<Vec<String>> {
    // Limit extra parsing for changed predicates late in a large function.
    // Refusing to evaluate an oversized prefix preserves the existing verdict.
    const MAX_PREFIX_BYTES: usize = 8 * 1024;
    let mut lines = source
        .split_inclusive('\n')
        .skip(owner.start_line.checked_sub(1)?);
    let mut prefix = String::new();
    for _ in owner.start_line..line {
        let raw = lines.next()?;
        if raw.len() > MAX_PREFIX_BYTES - prefix.len() {
            return None;
        }
        prefix.push_str(raw);
    }
    let header = lines.next()?.trim_end();
    if header.len() > MAX_PREFIX_BYTES - prefix.len()
        || header.trim() != new.trim()
        || !prefix.starts_with("def ")
    {
        return None;
    }
    prefix.push_str(header);
    let changed = prefix.len() - header.trim_start().len();
    prefix.push_str(" pass\n");
    let Mod::Module(module) = source_facts::parse_module_result(&owner.file, &prefix).ok()? else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    let (last, previous) = function.body.split_last()?;
    if !matches!(last, Stmt::If(statement) if usize::from(statement.start()) == changed) {
        return None;
    }
    previous
        .iter()
        .map(|statement| {
            let Stmt::If(guard) = statement else {
                return None;
            };
            if !guard.orelse.is_empty() {
                return None;
            }
            Some(
                prefix
                    .get(usize::from(guard.test.start())..usize::from(guard.test.end()))?
                    .to_owned(),
            )
        })
        .collect()
}

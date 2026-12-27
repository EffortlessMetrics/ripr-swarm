//! A changed comparison after a skipped rebinding, or an added comparison in an
//! `and`, can be tested directly on each strong call's scalar argument values.

use super::{
    BoundaryActivation, CallRow, PythonAssertionFocus, PythonBoundaryEvidence, PythonOwner,
    PythonRelatedCandidate, ValueContext, ValueFact, literal_value,
    strong_owner_call_rows_with_gaps, unrebound_constants,
};
use crate::analysis::language::python::{
    connective_swap, guard_activation, guard_atoms, source_facts,
};
use rustpython_parser::ast::{Mod, Ranged, Stmt};

mod equality_order;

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

fn if_condition(line: &str) -> Option<&str> {
    line.trim()
        .strip_prefix("if ")?
        .strip_suffix(':')
        .map(str::trim)
}

pub(in crate::analysis::language::python) fn comparison_evidence(
    edit: (usize, &str, &str),
    sole_line: bool,
    owner: &PythonOwner,
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    if sole_line
        && let Some(evidence) = equality_order::evidence(edit, owner, source, candidates, focus)
    {
        return Some(evidence);
    }
    same_result_gap(edit, owner, source, candidates, focus)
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

/// True when the old and the new line are each one `if` comparison of
/// `operand` with an integer literal, and every row gives both the same
/// result. An unreadable line or value is never agreement.
pub(super) fn literal_comparison_agrees(
    new: &str,
    old: &str,
    operand: &str,
    rows: &[CallRow],
) -> bool {
    let comparison = |line| {
        if_condition(line)
            .and_then(Comparison::parse)
            .filter(|comparison: &Comparison<'_>| {
                let integer = |text: &str| text.parse::<i128>().is_ok();
                (comparison.left == operand && integer(comparison.right))
                    || (comparison.right == operand && integer(comparison.left))
            })
    };
    let (Some(new), Some(old)) = (comparison(new), comparison(old)) else {
        return false;
    };
    !rows.is_empty()
        && rows
            .iter()
            .all(|row| matches!((old.holds(row), new.holds(row)), (Some(a), Some(b)) if a == b))
}

/// Return only an exclusion. A row which changes branch, or an unreadable
/// path or call, leaves the other oracle and boundary rules in charge.
fn same_result_gap(
    (line, new, old): (usize, &str, &str),
    owner: &PythonOwner,
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    let indentation = |line: &str| line.len() - line.trim_start().len();
    if new.get(..indentation(new)) != old.get(..indentation(old)) {
        return None;
    }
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
    // A direct call of a recursive or wrapped owner does not enumerate the
    // values with which its body actually evaluates the predicate.
    if owner.owner_kind != Some(crate::domain::OwnerKind::Function)
        || !owner.class_path.is_empty()
        || !owner.decorators.is_empty()
        || owner.term_facts.calls_own_name()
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
    let constants = unrebound_constants(owner, candidates);
    let (rows, gaps) = strong_owner_call_rows_with_gaps(owner, &constants, candidates, focus);
    if rows.is_empty() || gaps {
        return None;
    }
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
    for row in &rows {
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
    let observed_values = observed_arguments(&rows);
    Some(PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        discriminator: Some(format!("({old_condition}) != ({new_condition})")),
        observed_calls: Default::default(),
        observed_values,
        reason: format!(
            "Every strong related call gives `{old_condition}` and `{new_condition}` the same truth value, so no observed input selects a different branch"
        ),
    })
}

fn observed_arguments(rows: &[CallRow]) -> Vec<ValueFact> {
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

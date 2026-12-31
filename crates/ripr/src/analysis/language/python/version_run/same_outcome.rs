//! Withhold boundary credit when every strong call gets the same observable
//! outcome from the old and the new comparison header, although the comparison
//! itself may differ (#22273).
//!
//! A nested arm, a later check, or another guard can decide the same result
//! the tests read, so the call on the limit gives the same answer either way.

use super::super::PythonOwner;
use super::super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::super::boundary::predicate_edit::same_order::region_for_header;
use super::super::boundary::predicate_edit::{
    branch_condition, observed_arguments, whole_condition_gap,
};
use super::super::boundary::{
    BoundaryActivation, CallRow, PythonBoundaryEvidence, constructor_call_rows,
    integer_equivalent_rewrite, owner_call_rows_for_candidate_lenient,
    strong_owner_call_rows_with_gaps, unrebound_constants, weaker_owner_call_rows,
};
use super::super::related_tests::PythonRelatedCandidate;
use super::telling_input::{Arguments, telling_input, telling_outcome_separator};
use super::witness::{WitnessSite, literal, may_replace, with_versions};
use super::{Module, Run};
use crate::analysis::language::python::OwnerKind;
use crate::analysis::language::python::PythonTest;
use crate::analysis::language::python::constant_arithmetic::RunOwnersAndTests;
use crate::domain::OracleStrength;
use std::collections::{BTreeSet, HashSet};

#[cfg(test)]
mod tests;

fn row_arguments(owner: &PythonOwner, row: &CallRow, init_owner: bool) -> Option<Arguments> {
    let nothing = Module::read("", &[]);
    let positional_count = owner
        .parameters
        .iter()
        .take_while(|parameter| !parameter.keyword_only)
        .count();
    let mut positional = Vec::new();
    let mut keywords = Vec::new();
    for (index, parameter) in owner.parameters.iter().enumerate() {
        if init_owner && parameter.name == "self" {
            continue;
        }
        let binding = row.bindings.get(&parameter.name)?;
        let value = literal(binding.value.trim(), &nothing)?;
        if index < positional_count {
            positional.push(value);
        } else {
            keywords.push((parameter.name.clone(), value));
        }
    }
    Some((positional, keywords))
}

fn strong_related_candidates<'c, 'a>(
    related_candidates: &'c [PythonRelatedCandidate<'a>],
    focus: &PythonAssertionFocus,
) -> Vec<&'c PythonRelatedCandidate<'a>> {
    related_candidates
        .iter()
        .filter(|candidate| {
            candidate.relation.uses_oracle()
                && select_relevant_assertion(&candidate.test.assertions, Some(focus))
                    .assertion()
                    .is_some_and(|assertion| {
                        assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                    })
        })
        .collect()
}

fn strong_call_rows(
    owner: &PythonOwner,
    owner_source: &str,
    edit: (&str, Option<&str>),
    constants: &[super::super::module_constants::PythonModuleConstant],
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<(Vec<CallRow>, bool, String)> {
    let (mut rows, mut gaps) =
        strong_owner_call_rows_with_gaps(owner, constants, candidates, focus);
    let init_owner = owner.owner_kind == Some(OwnerKind::Method)
        && owner.name.as_str() == "__init__"
        && !owner.class_path.is_empty();
    let callable = if init_owner {
        owner.class_path.clone()
    } else {
        owner.name.clone()
    };
    if init_owner {
        let strong = strong_related_candidates(candidates, focus);
        if rows.is_empty() {
            if let Some(built) =
                constructor_call_rows(owner, owner_source, edit, constants, &strong)
                && !built.is_empty()
            {
                rows = built;
                gaps = false;
            }
        }
        if rows.is_empty() && !strong.is_empty() {
            let mut stand_in = owner.clone();
            stand_in.name.clone_from(&owner.class_path);
            stand_in.qualified_name.clone_from(&owner.class_path);
            stand_in.owner_kind = Some(OwnerKind::Function);
            stand_in.class_path.clear();
            for candidate in &strong {
                rows.extend(owner_call_rows_for_candidate_lenient(
                    &stand_in, constants, candidate,
                ));
            }
            gaps = false;
        }
    }
    Some((rows, gaps, callable))
}

pub(in crate::analysis::language::python) fn same_outcome_evidence(
    edit: (usize, &str, &str),
    owner: &PythonOwner,
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    run: RunOwnersAndTests<'_>,
) -> Option<PythonBoundaryEvidence> {
    let (line, new_line, old_line) = edit;
    let init_owner = owner.owner_kind == Some(OwnerKind::Method)
        && owner.name.as_str() == "__init__"
        && !owner.class_path.is_empty()
        && owner.decorators.is_empty();
    let function_owner = owner.owner_kind == Some(OwnerKind::Function)
        && owner.class_path.is_empty()
        && owner.decorators.is_empty();
    if (!function_owner && !init_owner)
        || owner.term_facts.calls_own_name()
        || integer_equivalent_rewrite(new_line, old_line)
    {
        return None;
    }
    if branch_condition(new_line).is_none() || branch_condition(old_line).is_none() {
        return None;
    }
    let old_condition = branch_condition(old_line)?;
    let new_condition = branch_condition(new_line)?;
    if old_condition == new_condition && old_line.trim() == new_line.trim() {
        return None;
    }
    if whole_condition_gap(edit, owner, candidates).is_some() {
        return None;
    }
    let constants = unrebound_constants(owner, candidates);
    let trusted_constants: HashSet<&str> = constants.iter().map(|c| c.name.as_str()).collect();
    let (rows, _gaps, callable) = strong_call_rows(
        owner,
        source,
        (new_line, Some(old_line)),
        &constants,
        candidates,
        focus,
    )?;
    if rows.is_empty() {
        return None;
    }
    let site = WitnessSite {
        source,
        line,
        old_line_text: old_line,
    };
    let (owners, all_tests) = run;
    let tests: Vec<&PythonTest> = all_tests
        .iter()
        .filter(|test| {
            candidates
                .iter()
                .any(|candidate| candidate.test.file == test.file)
        })
        .collect();
    let (discriminator, results_text) = with_versions(owner, site, |old_module, new_module| {
        let mut read = BTreeSet::new();
        for row in rows.iter().chain(
            weaker_owner_call_rows(owner, &constants, candidates, focus)
                .iter()
                .flatten(),
        ) {
            let (positional, keywords) = row_arguments(owner, row, init_owner)?;
            let mut old_run = Run::new(old_module);
            let mut new_run = Run::new(new_module);
            let before = old_run.answer(&callable, positional.clone(), keywords.clone())?;
            let after = new_run.answer(&callable, positional, keywords)?;
            read.extend(old_run.read);
            read.extend(new_run.read);
            if !before.alike(&after, |left, right| left.equals(right) == Some(true)) {
                return None;
            }
        }
        let module = owners
            .iter()
            .find(|module| module.is_module_owner() && module.file == owner.file)?;
        let replaced = |name: &String| {
            owner.module_constants.iter().any(|constant| {
                constant.name == *name && !trusted_constants.contains(name.as_str())
            }) || module.foreign_writes.may_rebind(name, &owner.file)
                || tests.iter().any(|test| may_replace(test, name))
        };
        if read.iter().any(replaced) {
            return None;
        }
        let arguments: Vec<Arguments> = rows
            .iter()
            .filter_map(|row| row_arguments(owner, row, init_owner))
            .collect();
        let changed = &[old_line, new_line];
        let input = region_for_header(old_line, new_line).or_else(|| {
            let old_condition = branch_condition(old_line)?;
            let new_condition = branch_condition(new_line)?;
            (old_condition == new_condition).then(|| old_condition.to_string())
        })?;
        let results_text = telling_input(owner, (old_module, new_module), &arguments, changed)
            .or_else(|| {
                telling_outcome_separator(
                    owner,
                    &callable,
                    (old_module, new_module),
                    &arguments,
                    changed,
                )
            })
            .map(|found| found.results)
            .unwrap_or_else(|| {
                "every strong related call gets the same observable outcome on both versions"
                    .to_string()
            });
        Some((input, results_text))
    })?;
    Some(PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        discriminator: Some(discriminator),
        observed_calls: Default::default(),
        observed_values: observed_arguments(&rows),
        reason: format!(
            "Every strong related call gets the same result from `{old_condition}` and `{new_condition}`; {results_text}"
        ),
    })
}

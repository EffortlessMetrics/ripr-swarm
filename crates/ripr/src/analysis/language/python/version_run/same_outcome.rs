//! Withhold boundary credit when every strong call gets the same observable
//! outcome from the old and the new comparison header, although the comparison
//! itself may differ (#22273).
//!
//! A nested arm, a later check, or another guard can decide the same result
//! the tests read, so the call on the limit gives the same answer either way.

use super::super::PythonOwner;
use super::super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::super::boundary::predicate_edit::same_order::region_for_header;
use super::super::boundary::predicate_edit::{branch_condition, observed_arguments};
use super::super::boundary::{
    BoundaryActivation, CallRow, PythonBoundaryEvidence, constructor_call_rows,
    integer_equivalent_rewrite, strong_owner_call_rows_with_gaps, unrebound_constants,
};
use super::super::related_tests::PythonRelatedCandidate;
use super::super::source_facts::parse_module_result;
use super::super::static_limits::is_simple_python_identifier;
use super::telling_input::{Arguments, telling_input};
use super::witness::{WitnessSite, literal, with_versions};
use super::{Module, Run};
use crate::analysis::language::python::OwnerKind;
use crate::domain::OracleStrength;
use rustpython_parser::ast::{Expr, Mod, Stmt};

#[cfg(test)]
mod tests;
use super::super::module_constants::visit_exprs_in_statements;

/// Names the new condition spells, and owner parameters, are allowed on the old
/// condition; other reads (a local the edit deletes, an attribute) cannot credit
/// a boundary the call may not have run.
fn old_condition_reads_stale_operands(
    owner: &PythonOwner,
    old_line: &str,
    new_line: &str,
) -> Option<()> {
    let old = branch_condition(old_line)?;
    let new = branch_condition(new_line)?;
    let mut allowed: std::collections::BTreeSet<String> = owner
        .parameters
        .iter()
        .map(|parameter| parameter.name.clone())
        .collect();
    for word in new.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_') {
        if is_simple_python_identifier(word) {
            allowed.insert(word.to_string());
        }
    }
    let Mod::Module(module) =
        parse_module_result(&owner.file, &format!("_ = (\n{old}\n)\n")).ok()?
    else {
        return None;
    };
    let [Stmt::Expr(expression)] = module.body.as_slice() else {
        return None;
    };
    let mut stale = false;
    visit_exprs_in_statements(
        std::slice::from_ref(&Stmt::Expr(expression.clone())),
        &mut |part| match part {
            Expr::Name(name) if !allowed.contains(name.id.as_str()) => stale = true,
            Expr::Attribute(attribute) => {
                if let Expr::Name(base) = attribute.value.as_ref()
                    && !allowed.contains(base.id.as_str())
                {
                    stale = true;
                }
            }
            _ => {}
        },
    );
    stale.then_some(())
}

fn row_arguments(owner: &PythonOwner, row: &CallRow) -> Option<Arguments> {
    let nothing = Module::read("", &[]);
    let positional_count = owner
        .parameters
        .iter()
        .take_while(|parameter| !parameter.keyword_only)
        .count();
    let mut positional = Vec::new();
    let mut keywords = Vec::new();
    for (index, parameter) in owner.parameters.iter().enumerate() {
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
    if init_owner && rows.is_empty() {
        let strong = strong_related_candidates(candidates, focus);
        match constructor_call_rows(owner, owner_source, edit, constants, &strong) {
            Some(built) if !built.is_empty() => {
                rows = built;
                gaps = false;
            }
            _ if !strong.is_empty() => return None,
            _ => {}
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
    let constants = unrebound_constants(owner, candidates);
    let (rows, gaps, callable) = strong_call_rows(
        owner,
        source,
        (new_line, Some(old_line)),
        &constants,
        candidates,
        focus,
    )?;
    if old_condition_reads_stale_operands(owner, old_line, new_line).is_some() {
        return (!rows.is_empty())
            .then(|| stale_operand_evidence(owner, old_condition, new_condition, &rows));
    }
    if rows.is_empty() || gaps {
        return None;
    }
    let site = WitnessSite {
        source,
        line,
        old_line_text: old_line,
    };
    let (discriminator, results_text) = with_versions(owner, site, |old_module, new_module| {
        for row in &rows {
            let (positional, keywords) = row_arguments(owner, row)?;
            let mut old_run = Run::new(old_module);
            let mut new_run = Run::new(new_module);
            let before = old_run.outcome_call(&callable, positional.clone(), keywords.clone())?;
            let after = new_run.outcome_call(&callable, positional, keywords)?;
            if !before.same_observable(&after) {
                return None;
            }
        }
        let arguments: Vec<Arguments> = rows
            .iter()
            .filter_map(|row| row_arguments(owner, row))
            .collect();
        let telling = telling_input(
            owner,
            (old_module, new_module),
            &arguments,
            &[old_line, new_line],
        );
        let input = telling
            .as_ref()
            .map(|found| found.input.clone())
            .or_else(|| region_for_header(old_line, new_line))
            .or_else(|| Some(format!("({old_condition}) != ({new_condition})")))?;
        let results = telling.map(|found| found.results).unwrap_or_else(|| {
            "another input would return or raise differently on the two versions".to_string()
        });
        Some((input, results))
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

fn stale_operand_evidence(
    owner: &PythonOwner,
    old_condition: &str,
    new_condition: &str,
    rows: &[CallRow],
) -> PythonBoundaryEvidence {
    let parameter = owner
        .parameters
        .first()
        .map(|parameter| parameter.name.as_str())
        .unwrap_or("the parameter");
    PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        discriminator: Some(format!(
            "{parameter} on which `{old_condition}` and `{new_condition}` differ"
        )),
        observed_calls: Default::default(),
        observed_values: observed_arguments(rows),
        reason: format!(
            "The old condition `{old_condition}` reads a name or attribute the new line `{new_condition}` no longer uses, so a call on the limit may not have exercised that read"
        ),
    }
}

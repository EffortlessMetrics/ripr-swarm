//! `pytest.raises` calls whose raise comes from a changed raising guard (#22358).
//!
//! Operand activation normally reads only strong exact-value calls. A call
//! inside `pytest.raises` whose failure on the old line comes from the edited
//! `and`/`or` chain is an input for the same rule, while one that stops at an
//! earlier guard stays out (#21846).

use super::super::admission::mentions_word;
use super::super::boundary::{
    CallRow, PythonOwnerCallValues, owner_call_rows_for_candidate, unrebound_constants,
};
use super::super::guard_activation::{raises_before_line, walk_guards_before_line};
use super::super::guard_atoms::guard_condition_holds;
use super::super::module_constants::{PythonModuleConstant, visit_statements};
use super::super::owner_method_result::with_owner_body;
use super::super::raising_calls::{ExpectedRaises, is_wrapped};
use super::super::related_tests::PythonRelatedCandidate;
use super::super::{PythonOwner, PythonTest, expr_full_name};
use super::Edit;
use crate::domain::OracleKind;
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};

struct WitnessContext<'a> {
    owner: &'a PythonOwner,
    owner_source: &'a str,
    old_line: &'a str,
    new_line: &'a str,
    edit: &'a Edit,
    related_candidates: &'a [PythonRelatedCandidate<'a>],
    constants: &'a [PythonModuleConstant],
}

/// Strong related calls inside `pytest.raises` whose failure traces to a changed
/// raising-guard operand (#22358). `None` refuses the extension.
fn raising_guard_witness_rows(ctx: &WitnessContext<'_>) -> Option<Vec<CallRow>> {
    if ctx.edit.new.returns || ctx.edit.wrapped {
        return Some(Vec::new());
    }
    if is_wrapped(ctx.owner) {
        return None;
    }
    let Some(expected) = ExpectedRaises::read(ctx.owner, ctx.related_candidates) else {
        return Some(Vec::new());
    };
    let Some(guard_line) = header_line(ctx.owner_source, ctx.new_line) else {
        return Some(Vec::new());
    };
    let Some(raised) = guard_always_raises(ctx.owner, ctx.owner_source, ctx.new_line) else {
        return Some(Vec::new());
    };
    let Some(old_condition) = guard_condition_text(ctx.old_line) else {
        return Some(Vec::new());
    };
    let mut rows = Vec::new();
    for candidate in ctx.related_candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        let Some(call_rows) = owner_call_rows_for_candidate(ctx.owner, ctx.constants, candidate)
        else {
            continue;
        };
        for row in call_rows {
            if !expected_row(&expected, &row, candidate.test) {
                continue;
            }
            if !test_expects_exception(candidate.test, &raised) {
                continue;
            }
            if stops_at_earlier_raise(ctx.owner, ctx.owner_source, guard_line, &row, ctx.constants)
                != Some(false)
            {
                continue;
            }
            match guard_condition_holds(
                ctx.owner,
                &old_condition,
                guard_line,
                &row,
                ctx.constants,
                ctx.owner_source,
            ) {
                Some(true) | None => continue,
                Some(false) => {}
            }
            rows.push(row);
        }
    }
    Some(rows)
}

/// Operand rows from qualifying `raises` calls for a changed guard header line.
pub(super) fn raising_guard_call_values_for_edit(
    owner: &PythonOwner,
    owner_source: &str,
    old_line: &str,
    new_line: &str,
    edit: &Edit,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<Vec<PythonOwnerCallValues>> {
    let constants = unrebound_constants(owner, related_candidates);
    let ctx = WitnessContext {
        owner,
        owner_source,
        old_line,
        new_line,
        edit,
        related_candidates,
        constants: &constants,
    };
    raising_guard_witness_rows(&ctx)
        .map(|rows| rows.into_iter().map(PythonOwnerCallValues::from).collect())
}

/// [`raising_guard_witness_rows`] for a changed `if`/`elif` header line.
pub(super) fn raising_guard_witness_rows_for_change(
    owner: &PythonOwner,
    owner_source: &str,
    old_line: &str,
    new_line: &str,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &super::super::assertion_selection::PythonAssertionFocus,
) -> Option<Vec<CallRow>> {
    let _ = focus;
    let edit = super::edited_operand(old_line, new_line, || super::bool_is_builtin(owner_source))?;
    let constants = unrebound_constants(owner, related_candidates);
    let ctx = WitnessContext {
        owner,
        owner_source,
        old_line,
        new_line,
        edit: &edit,
        related_candidates,
        constants: &constants,
    };
    raising_guard_witness_rows(&ctx)
}

fn guard_condition_text(header: &str) -> Option<String> {
    let trimmed = header.trim();
    let rest = trimmed
        .strip_prefix("if ")
        .or_else(|| trimmed.strip_prefix("elif "))
        .or_else(|| trimmed.strip_prefix("while "))?;
    Some(rest.trim_end_matches(':').trim().to_string())
}

fn header_line(owner_source: &str, header: &str) -> Option<usize> {
    let target = header.trim();
    owner_source
        .lines()
        .enumerate()
        .find_map(|(index, line)| (line.trim() == target).then_some(index + 1))
}

/// The class name of the `raise` that ends the guarded body, when the body is
/// only that `raise`.
fn guard_always_raises(owner: &PythonOwner, owner_source: &str, header: &str) -> Option<String> {
    let header_condition = guard_condition_text(header)?;
    with_owner_body(owner_source, owner, |body| {
        body.iter().find_map(|stmt| {
            let Stmt::If(branch) = stmt else {
                return None;
            };
            let source = owner_source.get(usize::from(branch.range().start())..)?;
            let first = source.lines().next()?.trim().trim_end_matches(':');
            let condition = guard_condition_text(first)?;
            (condition == header_condition).then(|| always_raises(&branch.body))
        })
    })
    .flatten()
    .flatten()
}

fn always_raises(block: &[Stmt]) -> Option<String> {
    let Some(Stmt::Raise(ast::StmtRaise {
        exc: Some(raised), ..
    })) = block.last()
    else {
        return None;
    };
    let mut returns = false;
    visit_statements(block, &mut |stmt| {
        returns |= matches!(stmt, Stmt::Return(_));
    });
    let class = match raised.as_ref() {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    let name = expr_full_name(class)?;
    let short = name
        .rsplit('.')
        .next()
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .unwrap_or(name);
    (!returns).then_some(short)
}

fn expected_row(expected: &ExpectedRaises, row: &CallRow, test: &PythonTest) -> bool {
    if expected.contains(row) {
        return true;
    }
    test.assertions.iter().any(|assertion| {
        assertion.line == row.line
            && assertion
                .callable_call
                .as_deref()
                .is_some_and(|call| call == row.text)
    })
}

fn test_expects_exception(test: &PythonTest, class: &str) -> bool {
    test.assertions.iter().any(|assertion| {
        matches!(
            assertion.oracle_kind,
            OracleKind::ExactErrorVariant | OracleKind::BroadError
        ) && mentions_word(&assertion.gate_text, class)
    })
}

#[cfg(test)]
mod smoke {
    use super::super::super::{
        assertion_selection::PythonAssertionFocus,
        boundary::owner_call_rows_for_candidate,
        owners_tests::{extract_owners, extract_tests},
        probe_shape::{classify_probe_shape, classify_probe_shape_with_old},
        related_tests::related_test_candidates,
        workspace::owner_for_changed_line,
    };
    use super::super::{edited_operand, python_operand_evidence};
    use super::*;
    use std::path::Path;

    #[test]
    fn repro_raises_rows_are_collected() -> Result<(), String> {
        let owner_src = "def mk(ttl, strict=False):\n    if ttl < 0 or strict:\n        raise ValueError('bad')\n    return ttl\n";
        let old_line = "    if ttl < 0:";
        let new_line = "    if ttl < 0 or strict:";
        let owners = extract_owners(Path::new("src/m.py"), owner_src);
        let owner = owners.into_iter().find(|o| o.name == "mk").ok_or("owner")?;
        let test = "import pytest\nfrom src.m import mk\n\n\ndef test_bad():\n    with pytest.raises(ValueError):\n        mk(1, True)\n\n\ndef test_ok():\n    assert mk(2) == 2\n";
        let tests = extract_tests(Path::new("tests/test_mk.py"), test);
        let related = related_test_candidates(&owner, &tests);
        let focus = PythonAssertionFocus::for_change(
            classify_probe_shape(new_line).0,
            new_line,
            Some(old_line),
        );
        let edit = edited_operand(old_line, new_line, || true).ok_or("edit")?;
        let _constants = unrebound_constants(&owner, &related);
        let rows = raising_guard_call_values_for_edit(
            &owner, owner_src, old_line, new_line, &edit, &related,
        )
        .ok_or("values")?;
        assert!(
            !rows.is_empty(),
            "expected mk(1, True) row, count {}",
            rows.len()
        );
        assert!(
            python_operand_evidence(
                old_line,
                new_line,
                &owner,
                Some(owner_src),
                &related,
                &focus,
            )
            .is_none(),
            "operand should be activated"
        );
        let owners = [owner.clone()];
        let owner = owner_for_changed_line(Path::new("src/m.py"), 2, &owners).ok_or("owner")?;
        let (family, _) = classify_probe_shape_with_old(new_line, Some(old_line));
        let focus = PythonAssertionFocus::for_change(family, new_line, Some(old_line))
            .with_owner_source(Some(owner_src), 2, Some(old_line));
        let rows = raising_guard_call_values_for_edit(
            owner, owner_src, old_line, new_line, &edit, &related,
        )
        .ok_or("classify rows")?;
        assert!(
            !rows.is_empty(),
            "classify-style focus should still collect raises rows"
        );
        assert!(
            python_operand_evidence(old_line, new_line, owner, Some(owner_src), &related, &focus,)
                .is_none(),
            "classify-style focus should activate operand"
        );
        Ok(())
    }
}

/// Whether the call raises (or leaves) before the edited guard is evaluated.
fn stops_at_earlier_raise(
    owner: &PythonOwner,
    owner_source: &str,
    guard_line: usize,
    row: &super::super::boundary::CallRow,
    constants: &[PythonModuleConstant],
) -> Option<bool> {
    let Some(walk) = walk_guards_before_line(owner, owner_source, guard_line) else {
        return Some(false);
    };
    for (line, condition) in &walk {
        if guard_condition_holds(owner, condition, *line, row, constants, owner_source)
            != Some(true)
        {
            continue;
        }
        if guard_body_raises(owner, owner_source, *line, condition).is_some() {
            return Some(true);
        }
    }
    raises_before_line(owner, owner_source, guard_line, row, constants)
}

fn guard_body_raises(
    owner: &PythonOwner,
    owner_source: &str,
    header_line: usize,
    condition: &str,
) -> Option<String> {
    let lines = super::super::line_index::line_index(owner_source);
    let index = header_line.checked_sub(1)?;
    let header = lines.line(index)?.trim().trim_end_matches(':');
    let header_condition = guard_condition_text(header)?;
    if header_condition != condition {
        return None;
    }
    with_owner_body(owner_source, owner, |body| {
        body.iter().find_map(|stmt| {
            let Stmt::If(branch) = stmt else {
                return None;
            };
            let source = owner_source.get(usize::from(branch.range().start())..)?;
            let first = source.lines().next()?.trim().trim_end_matches(':');
            (guard_condition_text(first)? == condition).then(|| always_raises(&branch.body))
        })
    })
    .flatten()
    .flatten()
}

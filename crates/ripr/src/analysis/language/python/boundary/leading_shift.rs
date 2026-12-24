//! A parameter shifted by a constant before the changed comparison (#20310).
//!
//! `count -= 1` followed by `if count > 5:` rebinds the compared parameter,
//! so the boundary reader answered "unknown" and the finding kept the oracle
//! verdict for any literal argument, on or off the boundary. A leading
//! `name -= K` or `name += K` is closed integer arithmetic: the value the
//! comparison reads is the call's literal plus a constant.
//!
//! The reading only withholds. When every strong call's shifted value gives
//! the old and the new comparison the same result, no call is placed where
//! the edit shows. Anything else keeps the "rebound" answer, including a
//! call whose shifted value does split the two versions.
//!
//! Narrow by construction: a plain, undecorated, non-recursive module-level
//! function whose body opens (after an optional docstring) with the one
//! augmented assignment, and binds the name nowhere else.
//!
//! Static evidence only: this places a literal, it does not run the test.

use super::{Binding, CallRow, predicate_edit};
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::module_constants::{body_bound_names, body_rebinds_name};
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{SourceText, line_for_range_start};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{Constant, Expr, Mod, Operator, Stmt};
use std::path::Path;

/// True when `operand` is shifted by a leading constant in `owner` and the
/// old and new comparison agree at every row's shifted value.
pub(super) fn every_row_agrees(
    owner_source: &str,
    owner: &PythonOwner,
    operand: &str,
    new_line: &str,
    old_line: Option<&str>,
    rows: &[CallRow],
) -> bool {
    let Some(old_line) = old_line else {
        return false;
    };
    if rows.is_empty() {
        return false;
    }
    let Some(offset) = leading_offset(owner_source, owner, operand) else {
        return false;
    };
    let shifted: Option<Vec<CallRow>> = rows
        .iter()
        .map(|row| {
            let binding = row.bindings.get(operand)?;
            let value = binding.value.parse::<i128>().ok()?.checked_add(offset)?;
            let mut row = row.clone();
            row.bindings.insert(
                operand.to_owned(),
                Binding {
                    value: value.to_string(),
                    from_default: binding.from_default,
                },
            );
            Some(row)
        })
        .collect();
    shifted.is_some_and(|rows| {
        predicate_edit::literal_comparison_agrees(new_line, old_line, operand, &rows)
    })
}

/// The constant a leading `name -= K` / `name += K` adds to `name`.
fn leading_offset(owner_source: &str, owner: &PythonOwner, name: &str) -> Option<i128> {
    if owner.owner_kind != Some(OwnerKind::Function)
        || !owner.class_path.is_empty()
        || !owner.decorators.is_empty()
        || owner.term_facts.calls_own_name()
    {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<owner>"), owner_source) else {
        return None;
    };
    let text = SourceText::new(owner_source);
    let mut definitions = module.body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner.name => Some(function),
        _ => None,
    });
    let function = definitions.next()?;
    if definitions.next().is_some()
        || !function.decorator_list.is_empty()
        || line_for_range_start(&text, function.range) != owner.start_line
    {
        return None;
    }
    let mut body = function.body.as_slice();
    if let [Stmt::Expr(docstring), rest @ ..] = body
        && matches!(
            docstring.value.as_ref(),
            Expr::Constant(constant) if matches!(constant.value, Constant::Str(_))
        )
    {
        body = rest;
    }
    let [Stmt::AugAssign(shift), rest @ ..] = body else {
        return None;
    };
    let Expr::Name(target) = shift.target.as_ref() else {
        return None;
    };
    let Expr::Constant(constant) = shift.value.as_ref() else {
        return None;
    };
    let Constant::Int(amount) = &constant.value else {
        return None;
    };
    let amount: i128 = amount.to_string().parse().ok()?;
    let offset = match shift.op {
        Operator::Add => amount,
        Operator::Sub => amount.checked_neg()?,
        _ => return None,
    };
    if target.id.as_str() != name
        || body_rebinds_name(rest, name)
        || body_bound_names(rest)?.iter().any(|bound| bound == name)
    {
        return None;
    }
    Some(offset)
}

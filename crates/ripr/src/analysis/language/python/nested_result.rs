//! A test of an enclosing function needs a call path and an observation
//! path to the nested edit (RIPR-SPEC-0238 rule 31, #12182, #19169).

use super::arm_activation::{builtin_names_intact, scalar_kind};
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{CallRow, strong_owner_call_rows_with_gaps, unrebound_constants};
use super::constant_arithmetic::{literal, run};
use super::guard_activation::{GuardedArmGap, name_rebound_in_owner, python_guarded_arm_gap};
use super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::related_tests::{PythonRelatedCandidate, contains_call_name};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_start};
use super::table_rows::UnvariedTableOperand;
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{CmpOp, Expr, ExprCall, ExprContext, Mod, Stmt, UnaryOp};
use std::path::Path;

pub(super) enum NestedGap {
    Inactive(GuardedArmGap),
    Discarded(UnvariedTableOperand),
}

pub(super) fn python_nested_result_gap(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    source: Option<&str>,
    line_text: &str,
    old_line_text: Option<&str>,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<NestedGap> {
    if !owner.nested_called_by_parent
        || owner.owner_kind != Some(OwnerKind::Function)
        || candidates.is_empty()
        || candidates
            .iter()
            .any(|c| test_calls_name(c.test, &owner.name))
    {
        return None;
    }
    let (parent_name, _) = owner.qualified_name.rsplit_once('.')?;
    let returns = owner
        .nested_result_discarded
        .then(|| {
            std::iter::once(line_text)
                .chain(old_line_text)
                .map(plain_return)
                .collect::<Option<Vec<_>>>()
        })
        .flatten();
    if returns
        .as_ref()
        .is_some_and(|values| values.iter().all(|expr| matches!(expr, Expr::Constant(_))))
    {
        return Some(discarded_gap(owner, true));
    }

    let source = source?;
    let parent = owners.iter().find(|p| {
        p.file == owner.file
            && p.qualified_name == parent_name
            && p.start_line < owner.start_line
            && owner.end_line <= p.end_line
    })?;
    // The enclosing function's test calls stand for every run of the nested
    // one only while nothing calls the enclosing function again (#19548).
    if parent.term_facts.calls_own_name()
        || super::owner_reentry::reentered_through_its_file(parent, owners, Some(source))
    {
        return None;
    }
    let Mod::Module(module) = parse_module_result(&owner.file, source).ok()? else {
        return None;
    };
    // Even a comparison can call user code. Only read discarded calls
    // whose full argument list is scalar on each observed parent call.
    let constants = unrebound_constants(parent, candidates);
    let (rows, gaps) = strong_owner_call_rows_with_gaps(parent, &constants, candidates, focus);
    let scalar_call = |call: &ExprCall| {
        call.keywords.is_empty()
            && call.args.len() == owner.parameters.len()
            && call.args.iter().all(|arg| match arg {
                Expr::Constant(_) => true,
                Expr::Name(name) => {
                    let name = name.id.as_str();
                    !gaps
                        && !rows.is_empty()
                        && rows.iter().all(|row| {
                            row.bindings
                                .get(name)
                                .is_some_and(|binding| scalar_kind(&binding.value).is_some())
                        })
                        && !name_rebound_in_owner(source, parent, name)
                }
                _ => false,
            })
            && returns
                .as_ref()
                .is_none_or(|exprs| returns_complete(owner, call, exprs, &rows))
    };
    let text = SourceText::new(source);
    let mut sites = None;
    let mut only_result = false;
    let mut single_return = false;
    visit_statements(&module.body, &mut |stmt| {
        let Stmt::FunctionDef(def) = stmt else { return };
        let line = line_for_range_start(&text, def.range);
        if line == parent.start_line {
            sites = call_sites(&text, &def.body, &owner.name, &scalar_call);
        } else if line == owner.start_line {
            single_return =
                def.decorator_list.is_empty() && matches!(def.body.as_slice(), [Stmt::Return(_)]);
            only_result = def.decorator_list.is_empty() && value_body(&def.body, owner);
        }
    });

    // Evaluate guards with the enclosing owner's parameters. The test calls
    // render(value), not _name(v). One live use can still expose the edit.
    let mut excluded = None;
    let mut ignored = false;
    for (line, discarded) in sites? {
        if let Some(gap) = python_guarded_arm_gap(parent, source, line, candidates, focus) {
            excluded = Some(gap);
        } else if discarded {
            ignored = true;
        } else {
            return None;
        }
    }
    if !ignored {
        return excluded.map(NestedGap::Inactive);
    }
    if single_return && returns.is_some() {
        return Some(discarded_gap(owner, true));
    }
    // A discarded return can still mutate a value the test reads. Inspect
    // the whole nested body for predicate and local-assignment edits, and
    // refuse an effect on either side of the replacement.
    if only_result && old_line_text.is_none_or(|old| value_line(old, owner)) {
        if (source.contains("isinstance")
            || old_line_text.is_some_and(|old| old.contains("isinstance")))
            && !builtin_names_intact(
                owner,
                source,
                &["isinstance", "int", "float", "str", "bool"],
            )
        {
            return None;
        }
        return Some(discarded_gap(owner, owner.nested_result_discarded));
    }
    None
}

/// A bare mention can hand the nested function to another caller. Require
/// a direct call at each reference and bound the number of guard walks.
fn call_sites(
    text: &SourceText<'_>,
    body: &[Stmt],
    name: &str,
    scalar_call: &impl Fn(&ExprCall) -> bool,
) -> Option<Vec<(usize, bool)>> {
    let mut references = 0;
    let mut calls = Vec::new();
    let mut dynamic_scope = false;
    visit_exprs_in_statements(body, &mut |expr| match expr {
        Expr::Name(id) if id.id.as_str() == name => references += 1,
        Expr::Name(id) if matches!(id.id.as_str(), "locals" | "vars" | "exec" | "eval") => {
            dynamic_scope = true
        }
        Expr::Call(call) if matches!(call.func.as_ref(), Expr::Name(id) if id.id.as_str() == name) =>
        {
            calls.push((call.range, false));
        }
        _ => {}
    });
    if calls.is_empty() || calls.len() > 16 || calls.len() != references {
        return None;
    }
    visit_statements(body, &mut |stmt| {
        dynamic_scope |= matches!(stmt, Stmt::Nonlocal(_) | Stmt::Global(_));
    });
    visit_statements(body, &mut |stmt| {
        let value = match stmt {
            Stmt::Expr(expr) => expr.value.as_ref(),
            Stmt::Assign(assign) if !dynamic_scope => assign.value.as_ref(),
            _ => return,
        };
        let Expr::Call(call) = value else { return };
        if let Some((_, discarded)) = calls.iter_mut().find(|(range, _)| *range == call.range)
            && scalar_call(call)
        {
            *discarded = match stmt {
                Stmt::Assign(assign) => {
                    let [Expr::Name(local)] = assign.targets.as_slice() else {
                        return;
                    };
                    let mut uses = 0;
                    visit_exprs_in_statements(body, &mut |expr| {
                        if matches!(expr, Expr::Name(id) if id.id == local.id) {
                            uses += 1;
                        }
                    });
                    uses == 1
                }
                _ => true,
            };
        }
    });
    Some(
        calls
            .into_iter()
            .map(|(range, ignored)| (line_for_range_start(text, range), ignored))
            .collect(),
    )
}

fn value_line(line: &str, owner: &PythonOwner) -> bool {
    let line = line.trim();
    let statement = if line.ends_with(':') {
        format!("{line} pass")
    } else {
        line.to_string()
    };
    matches!(parse_module_result(Path::new("<nested-edit>"), &statement),
        Ok(Mod::Module(module)) if value_body(&module.body, owner))
}

/// Only read names bound by the call or a prior unconditional assignment.
/// Unresolved names and arithmetic can raise errors that the parent handles.
fn value_body(body: &[Stmt], owner: &PythonOwner) -> bool {
    let mut bound: Vec<&str> = owner.parameters.iter().map(|p| p.name.as_str()).collect();
    for stmt in body {
        let mut safe = true;
        let block = std::slice::from_ref(stmt);
        visit_statements(block, &mut |stmt| {
            safe &= match stmt {
                Stmt::Return(_) | Stmt::If(_) | Stmt::Pass(_) => true,
                Stmt::Assign(assign) => matches!(assign.targets.as_slice(), [Expr::Name(_)]),
                _ => false,
            };
        });
        visit_exprs_in_statements(block, &mut |expr| {
            safe &= match expr {
                Expr::Constant(_) | Expr::IfExp(_) | Expr::BoolOp(_) => true,
                Expr::Name(name) => {
                    name.ctx == ExprContext::Store
                        || bound.contains(&name.id.as_str())
                        || matches!(
                            name.id.as_str(),
                            "isinstance" | "int" | "float" | "str" | "bool"
                        )
                }
                Expr::Compare(c) => c
                    .ops
                    .iter()
                    .all(|op| matches!(op, CmpOp::Eq | CmpOp::NotEq | CmpOp::Is | CmpOp::IsNot)),
                Expr::UnaryOp(op) => op.op == UnaryOp::Not,
                Expr::Call(call) => {
                    matches!(call.func.as_ref(), Expr::Name(id) if id.id.as_str() == "isinstance")
                        && call.keywords.is_empty()
                        && matches!(call.args.as_slice(), [Expr::Name(_), Expr::Name(kind)]
                            if matches!(kind.id.as_str(), "int" | "float" | "str" | "bool"))
                }
                _ => false,
            };
        });
        if !safe {
            return false;
        }
        if let Stmt::Assign(assign) = stmt
            && let [Expr::Name(local)] = assign.targets.as_slice()
        {
            bound.push(local.id.as_str());
        }
    }
    true
}

fn discarded_gap(owner: &PythonOwner, statements_only: bool) -> NestedGap {
    let reason = if statements_only {
        format!(
            "the enclosing function calls `{}` only as a statement of its own, so its result reaches nothing the test asserts",
            owner.name
        )
    } else {
        format!(
            "the enclosing function ignores the result of `{}` on the observed inputs",
            owner.name
        )
    };
    NestedGap::Discarded(UnvariedTableOperand {
        reason,
        discriminator: format!(
            "an assertion on a value computed from the result of `{}`",
            owner.qualified_name
        ),
        action: format!(
            "Assert on a value that depends on the result of `{}`.",
            owner.qualified_name
        ),
    })
}

/// No explicit call or suspension. Even so, operators can dispatch to user
/// code or raise an exception, so the caller must check the argument values.
pub(super) fn plain_return(line: &str) -> Option<Expr> {
    let line = line.trim();
    let expr = line.strip_prefix("return")?;
    if !expr.starts_with([' ', '\t'])
        || expr.contains(['(', ':'])
        || expr
            .split(|ch: char| !(ch == '_' || ch.is_alphanumeric()))
            .any(|word| matches!(word, "await" | "yield" | "lambda"))
    {
        return None;
    }
    let Mod::Module(module) = parse_module_result(Path::new("<nested-return>"), line).ok()? else {
        return None;
    };
    let [Stmt::Return(ret)] = module.body.as_slice() else {
        return None;
    };
    Some(ret.value.as_deref()?.clone())
}

/// Require both versions to evaluate on each observed scalar binding.
/// In particular a caught division error still affects the parent.
fn returns_complete(
    owner: &PythonOwner,
    call: &ExprCall,
    exprs: &[Expr],
    rows: &[CallRow],
) -> bool {
    let completes = |row: Option<&CallRow>| {
        let mut bindings = Vec::new();
        for (param, arg) in owner.parameters.iter().zip(&call.args) {
            let value = match arg {
                Expr::Constant(_) => run(arg, &[]),
                Expr::Name(name) => row
                    .and_then(|row| row.bindings.get(name.id.as_str()))
                    .and_then(|binding| literal(&binding.value)),
                _ => None,
            };
            let Some(value) = value else { return false };
            bindings.push((param.name.clone(), value));
        }
        exprs
            .iter()
            .all(|expr| matches!(expr, Expr::Constant(_)) || run(expr, &bindings).is_some())
    };
    if call.args.iter().all(|arg| matches!(arg, Expr::Constant(_))) {
        completes(None)
    } else {
        !rows.is_empty() && rows.iter().all(|row| completes(Some(row)))
    }
}

fn test_calls_name(test: &PythonTest, name: &str) -> bool {
    contains_call_name(&test.body_text, name)
}

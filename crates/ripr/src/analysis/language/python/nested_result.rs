//! A test of an enclosing function needs a call path and an observation
//! path to the nested edit (RIPR-SPEC-0238 rule 31, #12182, #19169).

use super::arm_activation::builtin_names_intact;
use super::assertion_selection::PythonAssertionFocus;
use super::guard_activation::{GuardedArmGap, python_guarded_arm_gap};
use super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::related_tests::{PythonRelatedCandidate, contains_call_name};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_start};
use super::table_rows::UnvariedTableOperand;
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{Expr, Mod, Stmt};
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
    let plain_return =
        is_effect_free_return(line_text) && old_line_text.is_none_or(is_effect_free_return);
    if owner.nested_result_discarded && plain_return {
        return Some(discarded_gap(owner, true));
    }

    let source = source?;
    let parent = owners.iter().find(|p| {
        p.file == owner.file
            && p.qualified_name == parent_name
            && p.start_line < owner.start_line
            && owner.end_line <= p.end_line
    })?;
    let Mod::Module(module) = parse_module_result(&owner.file, source).ok()? else {
        return None;
    };
    let text = SourceText::new(source);
    let mut sites = None;
    let mut only_result = false;
    visit_statements(&module.body, &mut |stmt| {
        let Stmt::FunctionDef(def) = stmt else { return };
        let line = line_for_range_start(&text, def.range);
        if line == parent.start_line {
            sites = call_sites(&text, &def.body, &owner.name);
        } else if line == owner.start_line {
            only_result = def.decorator_list.is_empty() && value_body(&def.body);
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
    // A discarded return can still mutate a value the test reads. Inspect
    // the whole nested body for predicate and local-assignment edits, and
    // refuse an effect on either side of the replacement.
    if only_result && old_line_text.is_none_or(value_line) {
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
fn call_sites(text: &SourceText<'_>, body: &[Stmt], name: &str) -> Option<Vec<(usize, bool)>> {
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
        if let Some((_, discarded)) = calls.iter_mut().find(|(range, _)| *range == call.range) {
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

fn value_line(line: &str) -> bool {
    let line = line.trim();
    let statement = if line.ends_with(':') {
        format!("{line} pass")
    } else {
        line.to_string()
    };
    matches!(parse_module_result(Path::new("<nested-edit>"), &statement),
        Ok(Mod::Module(module)) if value_body(&module.body))
}

fn value_body(body: &[Stmt]) -> bool {
    let mut safe = true;
    visit_statements(body, &mut |stmt| {
        safe &= match stmt {
            Stmt::Return(_) | Stmt::If(_) | Stmt::Pass(_) => true,
            Stmt::Assign(assign) => matches!(assign.targets.as_slice(), [Expr::Name(_)]),
            _ => false,
        };
    });
    visit_exprs_in_statements(body, &mut |expr| {
        safe &= match expr {
            Expr::Constant(_)
            | Expr::Name(_)
            | Expr::IfExp(_)
            | Expr::Compare(_)
            | Expr::UnaryOp(_)
            | Expr::BinOp(_)
            | Expr::BoolOp(_) => true,
            Expr::Call(call) => {
                matches!(call.func.as_ref(), Expr::Name(id) if id.id.as_str() == "isinstance")
                    && call.keywords.is_empty()
                    && matches!(call.args.as_slice(), [Expr::Name(_), Expr::Name(kind)]
                        if matches!(kind.id.as_str(), "int" | "float" | "str" | "bool"))
            }
            _ => false,
        };
    });
    safe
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

/// A `return <expr>` line whose expression reads values without calling,
/// binding, suspending or yielding anything. Any `(` is treated as a possible
/// call, so `return f"@{m}"` and `return m + 1` qualify and `return g(m)` does
/// not.
pub(super) fn is_effect_free_return(line: &str) -> bool {
    let line = line.trim();
    let Some(expr) = line.strip_prefix("return") else {
        return false;
    };
    expr.starts_with([' ', '\t'])
        && !expr.contains(['(', ':'])
        && !expr
            .split(|ch: char| !(ch == '_' || ch.is_alphanumeric()))
            .any(|word| matches!(word, "await" | "yield" | "lambda"))
}

fn test_calls_name(test: &PythonTest, name: &str) -> bool {
    contains_call_name(&test.body_text, name)
}

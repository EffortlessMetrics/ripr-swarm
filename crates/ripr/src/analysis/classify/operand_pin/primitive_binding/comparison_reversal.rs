//! In a direct tail `if`, reversing a built-in integer comparison cannot
//! change the selected arm. Called for a verified, sole replaced file line.

use super::{RustIndex, TypeSite, closed_scope_with, function, items, type_is_primitive};
use crate::analysis::classify::const_readers::{pulls_in_unscanned_text, read_workspace_rust};
use crate::analysis::classify::owner_pin::{closed_dispatch::compute_sources_closed, target_root};
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::rust_index::find_owner_function;
use crate::analysis::syntax::name_scope_for_items;
use ra_ap_syntax::{AstNode, ast};
use std::path::Path;

pub(in crate::analysis) fn reversed_integer_guard(
    workspace_root: &Path,
    changed: &ChangedFile,
    index: &RustIndex,
) -> Option<()> {
    // Limit the whole-workspace proof below to the two default root files.
    if changed.path != Path::new("src/lib.rs") && changed.path != Path::new("src/main.rs") {
        return None;
    }
    let ([added], [removed]) = (
        changed.added_lines.as_slice(),
        changed.removed_lines.as_slice(),
    ) else {
        return None;
    };
    let line = added.new_side_line;
    if removed.line != line || !added.text.contains("if") || !added.text.contains(['<', '>', '=']) {
        return None;
    }
    let owner = find_owner_function(index, &changed.path, line)?;
    let function = function(owner, index)?;
    let list = function.body()?.stmt_list()?;
    let ast::Expr::IfExpr(branch) = list.tail_expr()? else {
        return None;
    };
    let ast::Expr::BinExpr(guard) = branch.condition()? else {
        return None;
    };
    if list.statements().next().is_some() {
        return None;
    }
    let facts = index.files().get(&owner.file)?;
    if changed.replacement_counterparts().get(&line)? != &removed
        || reversed_line(&facts.source, line, &guard)? != removed.text
    {
        return None;
    }
    reconstruct_old_source(&facts.source, changed)?;
    // Both versions must establish the same primitive from this file alone.
    // Imports or generated items may depend on a different base manifest.
    let root = function.syntax().parent()?;
    if !ast::SourceFile::can_cast(root.kind())
        || target_root(&owner.file, index, &Default::default()).as_ref() != Some(&owner.file)
        || !closed_scope_with(&root, false, None)
        || function
            .syntax()
            .descendants()
            .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    let bindings = name_scope_for_items(&items(&root));
    // Without statements the only admitted value names are direct parameters.
    // At least one operand must supply the integer type. An unsuffixed integer
    // literal then takes the other built-in operand's type.
    let operand = |expr: &ast::Expr| -> Option<Option<String>> {
        match expr {
            ast::Expr::Literal(lit) => {
                let ast::LiteralKind::IntNumber(number) = lit.kind() else {
                    return None;
                };
                number.value().ok()?;
                Some(number.suffix().map(str::to_owned))
            }
            ast::Expr::PathExpr(path) => {
                let name = path.syntax().text().to_string();
                let parameter = function.param_list()?.params().find(|p| {
                    p.pat()
                        .is_some_and(|pat| pat.syntax().text() == name.as_str())
                })?;
                let ty = parameter.ty()?.syntax().text().to_string();
                type_is_primitive(&ty, owner, index, TypeSite::Signature).then_some(Some(ty))
            }
            _ => None,
        }
    };
    let left = operand(&guard.lhs()?)?;
    let right = operand(&guard.rhs()?)?;
    let ty = left.as_deref().or(right.as_deref())?;
    (matches!(
        ty,
        "i8" | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
    ) && right.as_deref().is_none_or(|other| other == ty)
        && bindings.globs.is_empty()
        && !bindings
            .imports
            .iter()
            .any(|import| super::same_name(&import.bound, ty)))
    .then_some(())?;
    // A complete module path for this file alone does not rule out a second
    // target pasting it inside another type scope. Require the bounded Cargo
    // source inventory to match this index, and refuse opaque mounts (including
    // macro bodies and aliases) without interpreting their expansions.
    if crate::analysis::committed_source::current_overlay()
        .is_some_and(|overlay| overlay.dirty_paths().next().is_some())
        || !compute_sources_closed(index)
    {
        return None;
    }
    let files = read_workspace_rust(workspace_root)?;
    (files.len() == index.files().len()
        && files.iter().all(|(path, source)| {
            index
                .files()
                .get(path)
                .is_some_and(|facts| facts.source.as_ref() == source)
                && !pulls_in_unscanned_text(source)
        }))
    .then_some(())
}

/// Reverse only the three parsed tokens and preserve every byte outside them.
fn reversed_line(source: &str, line: usize, guard: &ast::BinExpr) -> Option<String> {
    let operator = guard.op_token()?;
    let reversed = match operator.text() {
        "<" => ">",
        ">" => "<",
        "<=" => ">=",
        ">=" => "<=",
        "==" => "==",
        "!=" => "!=",
        _ => return None,
    };
    let left = guard.lhs()?;
    let right = guard.rhs()?;
    let left_range: std::ops::Range<usize> = left.syntax().text_range().into();
    let right_range: std::ops::Range<usize> = right.syntax().text_range().into();
    let operator_range: std::ops::Range<usize> = operator.text_range().into();
    let before = source.get(..left_range.start)?;
    let after = source.get(right_range.end..)?;
    let left_space = source.get(left_range.end..operator_range.start)?;
    let right_space = source.get(operator_range.end..right_range.start)?;
    if before.bytes().filter(|b| *b == b'\n').count() + 1 != line
        || !left_space
            .bytes()
            .chain(right_space.bytes())
            .all(|b| matches!(b, b' ' | b'\t'))
    {
        return None;
    }
    let prefix = before.rsplit('\n').next()?;
    let suffix = after.split('\n').next()?.trim_end_matches('\r');
    Some(format!(
        "{prefix}{}{left_space}{reversed}{right_space}{}{suffix}",
        source.get(right_range)?,
        source.get(left_range)?
    ))
}

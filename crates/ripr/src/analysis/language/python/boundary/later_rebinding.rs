//! A parameter rebinding that runs only after the changed condition was read
//! (#20255).
//!
//! `if value <= floor: value = floor` rebinds the compared parameter, but the
//! comparison has already read the call's argument by then, so the boundary
//! can be placed like an unrebound parameter's.
//!
//! The reading is syntax-backed and narrow. The changed line must belong to
//! the condition of exactly one `if` / `elif` of the owner that no loop, no
//! `try` and no nested scope encloses, so the condition runs at most once per
//! call and source order is run order. Every store of the operand must start
//! below that condition. A condition holding a lambda, a comprehension or a
//! walrus, and an owner with a statement that binds names another way, keep
//! the "rebound" answer.

use super::guarded_rebinding::owner_function;
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::guard_activation::owner_binding_lines;
use crate::analysis::language::python::module_constants::{
    visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::SourceText;
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Ranged, Stmt};
use std::path::Path;

/// True when every rebinding of `operand` in `owner` runs after the condition
/// on the changed line.
pub(super) fn only_after_the_condition(
    owner_source: &str,
    owner: &PythonOwner,
    operand: &str,
    changed_line_text: &str,
) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), owner_source) else {
        return false;
    };
    let Some(function) = owner_function(&module.body, owner_source, owner) else {
        return false;
    };
    let mut opaque = false;
    visit_statements(&function.body, &mut |stmt| {
        opaque |= matches!(
            stmt,
            Stmt::Match(_)
                | Stmt::Import(_)
                | Stmt::ImportFrom(_)
                | Stmt::Global(_)
                | Stmt::Nonlocal(_)
                | Stmt::FunctionDef(_)
                | Stmt::AsyncFunctionDef(_)
                | Stmt::ClassDef(_)
                | Stmt::Try(_)
                | Stmt::TryStar(_)
                | Stmt::Delete(_)
        );
    });
    if opaque {
        return false;
    }
    let text = SourceText::new(owner_source);
    let changed = changed_line_text.trim();
    let mut conditions = Vec::new();
    collect_conditions(&function.body, &mut conditions);
    let mut holding = conditions.into_iter().filter(|test| {
        let first = text.line_for_offset(usize::from(test.range().start()));
        let last = text.line_for_offset(usize::from(test.range().end()));
        owner_source
            .lines()
            .skip(first.saturating_sub(1))
            .take(last + 1 - first)
            .any(|line| line.trim() == changed)
    });
    let (Some(condition), None) = (holding.next(), holding.next()) else {
        return false;
    };
    // The same text elsewhere in the owner (a loop's own condition) leaves
    // the changed line's place unknown.
    let same_text = owner_source
        .lines()
        .skip(owner.start_line.saturating_sub(1))
        .take(owner.end_line + 1 - owner.start_line)
        .filter(|line| line.trim() == changed)
        .count();
    if same_text != 1 || defers_or_binds(condition) {
        return false;
    }
    let end = condition.range().end();
    let last_line = text.line_for_offset(usize::from(end));
    let mut stores = 0usize;
    let mut before = false;
    visit_exprs_in_statements(&function.body, &mut |expr| {
        if let Expr::Name(found) = expr
            && !matches!(found.ctx, ExprContext::Load)
            && found.id.as_str() == operand
        {
            stores += 1;
            before |= found.range.start() < end;
        }
    });
    // The line reader sees binding forms the expression walk does not.
    stores > 0
        && !before
        && owner_binding_lines(owner_source, owner, operand)
            .iter()
            .all(|(index, _)| index + 1 >= last_line)
}

/// The conditions of every `if` / `elif` reached without entering a loop or
/// another scope.
fn collect_conditions<'a>(body: &'a [Stmt], out: &mut Vec<&'a Expr>) {
    for stmt in body {
        match stmt {
            Stmt::If(ast::StmtIf {
                test, body, orelse, ..
            }) => {
                out.push(test);
                collect_conditions(body, out);
                collect_conditions(orelse, out);
            }
            Stmt::With(with) => collect_conditions(&with.body, out),
            _ => {}
        }
    }
}

/// Whether part of the condition runs later than the condition itself, more
/// than once, or binds a name.
fn defers_or_binds(condition: &Expr) -> bool {
    match condition {
        Expr::Name(_) | Expr::Constant(_) => false,
        Expr::Attribute(found) => defers_or_binds(&found.value),
        Expr::UnaryOp(found) => defers_or_binds(&found.operand),
        Expr::BoolOp(found) => found.values.iter().any(defers_or_binds),
        Expr::BinOp(found) => defers_or_binds(&found.left) || defers_or_binds(&found.right),
        Expr::Compare(found) => {
            defers_or_binds(&found.left) || found.comparators.iter().any(defers_or_binds)
        }
        Expr::Subscript(found) => defers_or_binds(&found.value) || defers_or_binds(&found.slice),
        Expr::Tuple(found) => found.elts.iter().any(defers_or_binds),
        Expr::Call(found) => {
            defers_or_binds(&found.func)
                || found.args.iter().any(defers_or_binds)
                || found
                    .keywords
                    .iter()
                    .any(|keyword| defers_or_binds(&keyword.value))
        }
        _ => true,
    }
}

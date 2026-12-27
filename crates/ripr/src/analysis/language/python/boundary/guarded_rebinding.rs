//! A parameter rebinding that no read call can reach (#18203, shape B).
//!
//! `if unit == "K": n = n // 1024` rebinds the compared parameter, so the
//! boundary reader used to answer "unknown" and the finding kept the oracle
//! verdict, although every strong call passes a `unit` for which the guard
//! is false: the rebinding never runs, `n` keeps the call's value on every
//! row, and the boundary can be placed like an unrebound parameter's.
//!
//! The reading is syntax-backed and narrow. Every store of the operand in
//! the parsed owner must sit in the body of a top-level `if` of the owner
//! that has no `else` / `elif` and whose test is one comparison of another
//! parameter with a literal; that parameter is never stored; the owner
//! holds no statement that binds names another way; and every row binds
//! that parameter to a literal for which the comparison is false. Anything
//! else keeps the "rebound" answer.

use super::CallRow;
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::guard_activation::compare_literal_values;
use crate::analysis::language::python::module_constants::{
    visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{SourceText, line_for_range_start};
use rustpython_parser::ast::{self, CmpOp, Expr, ExprContext, Mod, Stmt};
use std::path::Path;

/// True when no row's call can run a rebinding of `operand` in `owner`.
pub(super) fn never_runs(
    owner_source: &str,
    owner: &PythonOwner,
    operand: &str,
    rows: &[CallRow],
) -> bool {
    if rows.is_empty() {
        return false;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), owner_source) else {
        return false;
    };
    let Some(function) = owner_function(&module.body, owner_source, owner) else {
        return false;
    };
    // Statements that bind a name without an assignment target, or whose
    // control flow this reading does not follow, refuse the whole owner.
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
    let stores = |body: &[Stmt], name: &str| {
        let mut count = 0usize;
        visit_exprs_in_statements(body, &mut |expr| {
            if let Expr::Name(found) = expr
                && !matches!(found.ctx, ExprContext::Load)
                && found.id.as_str() == name
            {
                count += 1;
            }
        });
        count
    };
    let mut guarded = 0usize;
    for stmt in &function.body {
        let inside = stores(std::slice::from_ref(stmt), operand);
        if inside == 0 {
            continue;
        }
        let Stmt::If(guard) = stmt else {
            return false;
        };
        let Some((parameter, op, literal)) = guard_comparison(guard, owner_source) else {
            return false;
        };
        let readable = guard.orelse.is_empty()
            && parameter != operand
            && owner.parameters.iter().any(|known| known.name == parameter)
            && stores(&function.body, parameter) == 0
            && rows.iter().all(|row| {
                row.bindings.get(parameter).is_some_and(|binding| {
                    compare_literal_values(&binding.value, op, literal) == Some(false)
                })
            });
        if !readable {
            return false;
        }
        guarded += inside;
    }
    guarded > 0
}

/// The parameter name, operator and literal text of a guard whose test is
/// exactly `name <op> literal`.
fn guard_comparison<'a>(
    guard: &'a ast::StmtIf,
    source: &'a str,
) -> Option<(&'a str, &'static str, &'a str)> {
    let Expr::Compare(compare) = guard.test.as_ref() else {
        return None;
    };
    let (Expr::Name(name), [op], [Expr::Constant(constant)]) = (
        compare.left.as_ref(),
        compare.ops.as_slice(),
        compare.comparators.as_slice(),
    ) else {
        return None;
    };
    let op = match op {
        CmpOp::Eq => "==",
        CmpOp::NotEq => "!=",
        CmpOp::Lt => "<",
        CmpOp::LtE => "<=",
        CmpOp::Gt => ">",
        CmpOp::GtE => ">=",
        _ => return None,
    };
    let literal =
        source.get(usize::from(constant.range.start())..usize::from(constant.range.end()))?;
    Some((name.id.as_str(), op, literal))
}

/// The parsed definition of `owner`: a function of the module or of a class
/// in it, on the owner's own line.
pub(super) fn owner_function<'a>(
    body: &'a [Stmt],
    owner_source: &str,
    owner: &PythonOwner,
) -> Option<&'a ast::StmtFunctionDef> {
    let text = SourceText::new(owner_source);
    let is_owner = |function: &ast::StmtFunctionDef| {
        function.name.as_str() == owner.name
            && line_for_range_start(&text, function.range) == owner.start_line
    };
    body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if is_owner(function) => Some(function),
        Stmt::ClassDef(class) => class.body.iter().find_map(|inner| match inner {
            Stmt::FunctionDef(function) if is_owner(function) => Some(function),
            _ => None,
        }),
        _ => None,
    })
}

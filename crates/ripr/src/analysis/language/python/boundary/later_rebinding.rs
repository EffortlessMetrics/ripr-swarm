//! A parameter rebinding that runs only after the changed condition was read
//! (#20255).
//!
//! `if value <= floor: value = floor` rebinds the compared parameter, but the
//! comparison has already read the call's argument by then, so the boundary
//! can be placed like an unrebound parameter's.
//!
//! The reading is syntax-backed and narrow. The changed line must belong to
//! the condition of the first statement the owner runs (below its docstring),
//! an `if`: the condition then runs once per call, before anything can leave,
//! raise, rebind or change either operand. A condition that may bind a name or
//! read an operand later (a walrus, a lambda, a comprehension) keeps the
//! "rebound" answer, as does one with any other form `reads_in_order` does not
//! list.

use super::guarded_rebinding::owner_function;
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::SourceText;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// True when the changed line belongs to a condition that every rebinding in
/// `owner` runs after.
pub(super) fn only_after_the_condition(
    owner_source: &str,
    owner: &PythonOwner,
    changed_line_text: &str,
) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), owner_source) else {
        return false;
    };
    let Some(function) = owner_function(&module.body, owner_source, owner) else {
        return false;
    };
    let text = SourceText::new(owner_source);
    let changed = changed_line_text.trim();
    let first_run = function.body.iter().find(
        |stmt| !matches!(stmt, Stmt::Expr(expr) if matches!(expr.value.as_ref(), Expr::Constant(_))),
    );
    let Some(Stmt::If(ast::StmtIf {
        test: condition, ..
    })) = first_run
    else {
        return false;
    };
    let first = text.line_for_offset(usize::from(condition.range().start()));
    let last = text.line_for_offset(usize::from(condition.range().end()));
    if !owner_source
        .lines()
        .skip(first.saturating_sub(1))
        .take(last + 1 - first)
        .any(|line| line.trim() == changed)
    {
        return false;
    }
    // The same text elsewhere in the owner leaves the changed line's place
    // unknown.
    let same_text = owner_source
        .lines()
        .skip(owner.start_line.saturating_sub(1))
        .take(owner.end_line + 1 - owner.start_line)
        .filter(|line| line.trim() == changed)
        .count();
    same_text == 1 && reads_in_order(condition)
}

/// Whether the condition is built only of names, constants, attributes,
/// operators, comparisons, subscripts, displays and calls, which read each
/// operand once and bind nothing.
fn reads_in_order(condition: &Expr) -> bool {
    match condition {
        Expr::Name(_) | Expr::Constant(_) => true,
        Expr::Attribute(found) => reads_in_order(&found.value),
        Expr::UnaryOp(found) => reads_in_order(&found.operand),
        Expr::BoolOp(found) => found.values.iter().all(reads_in_order),
        Expr::BinOp(found) => reads_in_order(&found.left) && reads_in_order(&found.right),
        Expr::Compare(found) => {
            reads_in_order(&found.left) && found.comparators.iter().all(reads_in_order)
        }
        Expr::Subscript(found) => reads_in_order(&found.value) && reads_in_order(&found.slice),
        Expr::Tuple(found) => found.elts.iter().all(reads_in_order),
        Expr::List(found) => found.elts.iter().all(reads_in_order),
        Expr::Set(found) => found.elts.iter().all(reads_in_order),
        Expr::Call(found) => {
            reads_in_order(&found.func)
                && found.args.iter().all(reads_in_order)
                && found
                    .keywords
                    .iter()
                    .all(|keyword| reads_in_order(&keyword.value))
        }
        _ => false,
    }
}

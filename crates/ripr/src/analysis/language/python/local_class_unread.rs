//! A changed line in the body of a class written inside a function, where
//! the function never uses what the line stores (#23276).
//!
//! The body of such a class runs each time the function does, so its lines
//! belong to the function, and a test of the function reaches them:
//!
//! ```python
//! def describe(n):
//!     class Row:
//!         size = n + 1
//!
//!     return Row.size
//! ```
//!
//! That reach must not turn into credit for a class the function drops.
//! With `return n` in place of `return Row.size`, an exact assertion on
//! `describe(1)` passes on both versions. [`unused_local_class`] names the
//! class in that case, and the classifier withholds the result credit.
//!
//! The class counts as used when the function may see the changed line some
//! way this reading does not follow: the class has a base, a keyword or a
//! decorator (each may run code with the finished class), the function
//! mentions `locals`, `vars`, `globals`, `eval` or `exec`, or declares the
//! name `global` or `nonlocal`, or the function reads the class's name
//! outside the class. One kind of read does not count: `Row.other`, a plain
//! attribute other than the one name the changed line binds. Where the
//! changed line is not one plain `name = ...` or `name: T = ...` of the class
//! body, every read counts.

use super::PythonOwner;
use super::module_constants::{visit_exprs_in_statements, visit_statements_while, walk_expr};
use super::module_parse::parse_module_shared;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::collections::HashSet;

/// The class written inside `owner` whose body holds the changed `line`
/// (1-based), when the function cannot see what that line stores.
pub(super) fn unused_local_class(source: &str, owner: &PythonOwner, line: usize) -> Option<String> {
    let at = code_offset(source, line)?;
    let parsed = parse_module_shared(&owner.file, source).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let (name, body) = innermost_function(&module.body, at)?;
    if name != owner.name {
        return None;
    }
    let class = local_class_at(body, at)?;
    if !class.bases.is_empty() || !class.keywords.is_empty() || !class.decorator_list.is_empty() {
        return None;
    }
    let class_name = class.name.as_str();
    let bound = bound_name(&class.body, at);
    let inside = |range: rustpython_parser::text_size::TextRange| {
        class.range().start() <= range.start() && range.end() <= class.range().end()
    };
    let mut declared = false;
    visit_statements_while(body, &mut |statement| {
        let names = match statement {
            Stmt::Global(global) => &global.names,
            Stmt::Nonlocal(nonlocal) => &nonlocal.names,
            _ => return true,
        };
        declared |= names.iter().any(|name| name.as_str() == class_name);
        true
    });
    if declared {
        return None;
    }
    // Where the name only starts `Row.other`.
    let mut other_attribute = HashSet::new();
    let mut used = false;
    visit_exprs_in_statements(body, &mut |expression| {
        walk_expr(expression, &mut |expression| match expression {
            Expr::Attribute(attribute) => {
                if let (Expr::Name(base), Some(bound)) = (attribute.value.as_ref(), bound)
                    && base.id.as_str() == class_name
                    && matches!(attribute.ctx, ast::ExprContext::Load)
                    && attribute.attr.as_str() != bound
                    && !attribute.attr.starts_with("__")
                {
                    other_attribute.insert(base.range().start());
                }
            }
            Expr::Name(name) => {
                let id = name.id.as_str();
                if matches!(id, "locals" | "vars" | "globals" | "eval" | "exec") {
                    used = true;
                }
                if id == class_name
                    && !inside(name.range())
                    && !other_attribute.contains(&name.range().start())
                {
                    used = true;
                }
            }
            _ => {}
        });
    });
    (!used).then(|| class_name.to_string())
}

/// Byte offset of the first code character of the 1-based `line`.
fn code_offset(source: &str, line: usize) -> Option<usize> {
    let mut start = 0;
    for (index, text) in source.split_inclusive('\n').enumerate() {
        if index + 1 == line {
            let indent = text.len() - text.trim_start().len();
            return (!text.trim().is_empty()).then_some(start + indent);
        }
        start += text.len();
    }
    None
}

fn holds(range: rustpython_parser::text_size::TextRange, at: usize) -> bool {
    range.start().to_usize() <= at && at < range.end().to_usize()
}

/// The innermost function whose body holds `at`, with no class between: a
/// method of a class written inside a function is an owner of its own.
fn innermost_function(statements: &[Stmt], at: usize) -> Option<(&str, &[Stmt])> {
    let statement = statements
        .iter()
        .find(|statement| holds(statement.range(), at))?;
    let (name, body) = match statement {
        Stmt::FunctionDef(function) => (function.name.as_str(), function.body.as_slice()),
        Stmt::AsyncFunctionDef(function) => (function.name.as_str(), function.body.as_slice()),
        // A class body is searched on, for the methods in it.
        Stmt::ClassDef(class) => return innermost_function(&class.body, at),
        _ => {
            return blocks(statement)
                .into_iter()
                .find_map(|block| innermost_function(block, at));
        }
    };
    innermost_function(body, at).or(Some((name, body)))
}

/// The outermost class statement of a function body that holds `at`.
fn local_class_at(body: &[Stmt], at: usize) -> Option<&ast::StmtClassDef> {
    let statement = body.iter().find(|statement| holds(statement.range(), at))?;
    match statement {
        Stmt::ClassDef(class) => Some(class),
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) => None,
        _ => blocks(statement)
            .into_iter()
            .find_map(|block| local_class_at(block, at)),
    }
}

/// The statement lists a compound statement holds, definitions aside.
fn blocks(statement: &Stmt) -> Vec<&[Stmt]> {
    match statement {
        Stmt::If(stmt) => vec![stmt.body.as_slice(), stmt.orelse.as_slice()],
        Stmt::For(stmt) => vec![stmt.body.as_slice(), stmt.orelse.as_slice()],
        Stmt::AsyncFor(stmt) => vec![stmt.body.as_slice(), stmt.orelse.as_slice()],
        Stmt::While(stmt) => vec![stmt.body.as_slice(), stmt.orelse.as_slice()],
        Stmt::With(stmt) => vec![stmt.body.as_slice()],
        Stmt::AsyncWith(stmt) => vec![stmt.body.as_slice()],
        Stmt::Try(stmt) => try_blocks(&stmt.body, &stmt.handlers, &stmt.orelse, &stmt.finalbody),
        Stmt::TryStar(stmt) => {
            try_blocks(&stmt.body, &stmt.handlers, &stmt.orelse, &stmt.finalbody)
        }
        Stmt::Match(stmt) => stmt.cases.iter().map(|case| case.body.as_slice()).collect(),
        _ => Vec::new(),
    }
}

fn try_blocks<'a>(
    body: &'a [Stmt],
    handlers: &'a [ast::ExceptHandler],
    orelse: &'a [Stmt],
    finalbody: &'a [Stmt],
) -> Vec<&'a [Stmt]> {
    let mut blocks = vec![body, orelse, finalbody];
    blocks.extend(
        handlers
            .iter()
            .map(|ast::ExceptHandler::ExceptHandler(handler)| handler.body.as_slice()),
    );
    blocks
}

/// The one name the class-body statement at `at` binds, when it is a plain
/// `name = ...` or `name: T = ...` written directly in the class body.
fn bound_name(class_body: &[Stmt], at: usize) -> Option<&str> {
    let statement = class_body
        .iter()
        .find(|statement| holds(statement.range(), at))?;
    let target = match statement {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [target] => target,
            _ => return None,
        },
        Stmt::AnnAssign(assign) => assign.target.as_ref(),
        _ => return None,
    };
    match target {
        Expr::Name(name) => Some(name.id.as_str()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;

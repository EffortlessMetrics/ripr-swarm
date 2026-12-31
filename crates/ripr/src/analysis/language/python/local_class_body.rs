//! A changed line in the body of a class written directly in a function's
//! body (#23276).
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
//! Reach is all this reading establishes. Whether a test sees what the line
//! does depends on how the function uses the class afterwards
//! (`return Row.size`, `return Row().other`, `return n`), and on whether the
//! class statement runs at all, which nothing here follows. So
//! [`class_holding`] names the class, and the classifier gives no credit for
//! the line through any channel: the test is related, and the finding says
//! ripr cannot tell whether its assertion sees the change. The line that
//! opens the class, with its bases and decorators, reads the same way. A
//! removed line is read in the old file.
//!
//! A class under a block of the function (`if`, `for`, `with`, `try`) was
//! never an owner of its own and keeps the reading it had. A method of the
//! class is an owner of its own.

use super::PythonOwner;
use super::module_parse::parse_module_shared;
use rustpython_parser::ast::{Mod, Ranged, Stmt};

/// The class written directly in the body of `owner` that holds the changed
/// `line` (1-based).
pub(super) fn class_holding(source: &str, owner: &PythonOwner, line: usize) -> Option<String> {
    class_in_function(source, owner, line, true)
}

/// The same for a removed line, read in the old file at its old `line`. The
/// function may carry another name there (renamed in the same change), so
/// the innermost function around the line is taken as it stands.
pub(super) fn removed_class_holding(
    old_source: &str,
    owner: &PythonOwner,
    line: usize,
) -> Option<String> {
    class_in_function(old_source, owner, line, false)
}

fn class_in_function(
    source: &str,
    owner: &PythonOwner,
    line: usize,
    named_as_owner: bool,
) -> Option<String> {
    let at = code_offset(source, line)?;
    let parsed = parse_module_shared(&owner.file, source).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let Function {
        name,
        body,
        under_block,
    } = innermost_function(&module.body, at, false, false)?;
    // A function under a block of another function is not an owner, so its
    // lines are read with the function around it, as they always were.
    if under_block || (named_as_owner && name != owner.name) {
        return None;
    }
    body.iter().find_map(|statement| match statement {
        Stmt::ClassDef(class) if holds(class.range(), at) => Some(class.name.to_string()),
        _ => None,
    })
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

struct Function<'a> {
    name: &'a str,
    body: &'a [Stmt],
    /// Reached through a block (`if`, `for`, `with`, `try`) of a function
    /// around it, at any depth: nothing below such a block is an owner.
    under_block: bool,
}

/// The innermost function whose body holds `at`, through any block and any
/// class around it: a method of a class written inside a function is the
/// innermost function of its own lines. `in_function` says the statements
/// are inside a function's body, `in_block` that they are in a block of it.
fn innermost_function(
    statements: &[Stmt],
    at: usize,
    in_function: bool,
    in_block: bool,
) -> Option<Function<'_>> {
    let statement = statements
        .iter()
        .find(|statement| holds(statement.range(), at))?;
    let (name, body) = match statement {
        Stmt::FunctionDef(function) => (function.name.as_str(), function.body.as_slice()),
        Stmt::AsyncFunctionDef(function) => (function.name.as_str(), function.body.as_slice()),
        Stmt::ClassDef(class) => return innermost_function(&class.body, at, false, in_block),
        _ => {
            return blocks(statement).into_iter().find_map(|block| {
                innermost_function(block, at, in_function, in_block || in_function)
            });
        }
    };
    innermost_function(body, at, true, in_block).or(Some(Function {
        name,
        body,
        under_block: in_block,
    }))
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
    handlers: &'a [rustpython_parser::ast::ExceptHandler],
    orelse: &'a [Stmt],
    finalbody: &'a [Stmt],
) -> Vec<&'a [Stmt]> {
    let mut blocks = vec![body, orelse, finalbody];
    blocks.extend(handlers.iter().map(
        |rustpython_parser::ast::ExceptHandler::ExceptHandler(handler)| handler.body.as_slice(),
    ));
    blocks
}

#[cfg(test)]
mod tests;

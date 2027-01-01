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
//! opens the class, with its bases and decorators, reads the same way, and
//! so does a line of a function inside the class that is no owner of its
//! own. A removed line is read in the old file, under the owner it has there.
//!
//! A class under a block of the function (`if`, `for`, `with`, `try`) was
//! never an owner of its own and keeps the reading it had. A method of the
//! class is an owner of its own.

use super::PythonOwner;
use super::module_parse::parse_module_shared;
use rustpython_parser::ast::{Mod, Ranged, Stmt};

/// The class written directly in the body of `owner` that holds the changed
/// `line` (1-based), at any depth inside that class: a function inside the
/// class that is no owner of its own leaves its lines with `owner`.
pub(super) fn class_holding(source: &str, owner: &PythonOwner, line: usize) -> Option<String> {
    let at = code_offset(source, line)?;
    let parsed = parse_module_shared(&owner.file, source).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let mut around = Vec::new();
    functions_around(&module.body, at, &mut around);
    let named = || {
        around
            .iter()
            .rev()
            .filter(|function| function.name == owner.name)
    };
    // Functions of one name can stand inside each other: take the one that
    // ends where the owner does, and failing that the innermost.
    let function = named()
        .find(|function| line_of(source, function.end) == owner.end_line)
        .or_else(|| named().next())?;
    function.body.iter().find_map(|statement| match statement {
        Stmt::ClassDef(class) if holds(class.range(), at) => Some(class.name.to_string()),
        _ => None,
    })
}

/// The same for a removed line, read in the old file at its old `line`. The
/// function may carry another name there (renamed in the same change), so
/// the owner is the one the old file gives the line.
pub(super) fn removed_class_holding(
    old_source: &str,
    owner: &PythonOwner,
    line: usize,
) -> Option<String> {
    // Collecting the old file's owners is the costly step: take it only for
    // a line that stands in a class written in some function around it.
    if !in_some_local_class(&owner.file, old_source, line) {
        return None;
    }
    let owners = super::source_facts::extract_source_facts(&owner.file, old_source).owners;
    let old_owner = owners
        .iter()
        .filter(|old| !old.is_module_owner() && old.start_line <= line && line <= old.end_line)
        .min_by_key(|old| old.end_line - old.start_line)?;
    class_holding(old_source, old_owner, line)
}

fn in_some_local_class(file: &std::path::Path, source: &str, line: usize) -> bool {
    let Some(at) = code_offset(source, line) else {
        return false;
    };
    let Ok(parsed) = parse_module_shared(file, source) else {
        return false;
    };
    let Mod::Module(module) = parsed.as_ref() else {
        return false;
    };
    let mut around = Vec::new();
    functions_around(&module.body, at, &mut around);
    around.iter().any(|function| {
        function
            .body
            .iter()
            .any(|statement| matches!(statement, Stmt::ClassDef(_)) && holds(statement.range(), at))
    })
}

/// The 1-based line of the last character before byte offset `end`.
fn line_of(source: &str, end: usize) -> usize {
    let before = source.get(..end).unwrap_or(source).trim_end();
    before.bytes().filter(|byte| *byte == b'\n').count() + 1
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
    /// Byte offset just past the function.
    end: usize,
}

/// Every function around `at`, outermost first, through any block and any
/// class.
fn functions_around<'a>(statements: &'a [Stmt], at: usize, found: &mut Vec<Function<'a>>) {
    let Some(statement) = statements
        .iter()
        .find(|statement| holds(statement.range(), at))
    else {
        return;
    };
    let (name, body) = match statement {
        Stmt::FunctionDef(function) => (function.name.as_str(), function.body.as_slice()),
        Stmt::AsyncFunctionDef(function) => (function.name.as_str(), function.body.as_slice()),
        Stmt::ClassDef(class) => return functions_around(&class.body, at, found),
        _ => {
            for block in blocks(statement) {
                functions_around(block, at, found);
            }
            return;
        }
    };
    found.push(Function {
        name,
        body,
        end: statement.range().end().to_usize(),
    });
    functions_around(body, at, found);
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

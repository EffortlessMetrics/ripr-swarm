//! `x[0]` changed to `x[-1]` where `x` holds exactly one element (#20916).
//!
//! ```python
//! if len(texts) == 1:
//!     return texts[0]     # edit: texts[-1]
//! ```
//!
//! Both lines read the same element for every input that reaches them, so no
//! test tells them apart. That holds for a list. A one-entry dict has no key
//! `-1` and a class can define any `__getitem__`, so the reader asks for a
//! local that its function binds once, to a list display or a list
//! comprehension, and for a guard on its length directly around the edit.
//! Everything else is left to the other rules.

use super::module_constants::{
    ModuleBindingFacts, mentions_identifier, scope_binds_once, visit_exprs_in_statements,
    visit_statements,
};
use super::source_facts::parse_module_result;
use rustpython_parser::ast::{
    self, BoolOp, CmpOp, Constant, Expr, ExprSubscript, Mod, Ranged, Stmt, UnaryOp,
};
use rustpython_parser::text_size::TextRange;
use std::path::Path;

/// The local whose only element the old and the new line both read, when the
/// edit is that index and nothing else.
pub(super) fn sole_element_index(
    old_line: &str,
    new_line: &str,
    line: usize,
    source: &str,
) -> Option<String> {
    let spelled = |text: &str| text.contains("[0]") || text.contains('-');
    if !spelled(old_line) || !spelled(new_line) || !source.contains("len(") {
        return None;
    }
    let start = line_start(source, line)?;
    let end = start + new_line.trim_end().len();
    if source.get(start..end)? != new_line.trim_end() {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<sole-element>"), source) else {
        return None;
    };
    if !only_calls_len(source) || !ModuleBindingFacts::of(source, &module.body).unbound("len") {
        return None;
    }
    let (args, body) = innermost_function(&module.body, start)?;
    let (name, statement) = guarded_statement(body, start, end)?;
    let subscript = only_read_of(statement, &name)?;
    let index = subscript.slice.range();
    let (from, to) = (usize::from(index.start()), usize::from(index.end()));
    if from < start || to > end {
        return None;
    }
    let (before, after) = (source[start..from].trim(), source[to..end].trim());
    let old_index = old_line
        .trim()
        .strip_prefix(before)?
        .strip_suffix(after)?
        .trim();
    let other = match index_of(&subscript.slice)? {
        0 => "-1",
        _ => "0",
    };
    (old_index == other && holds_a_local_list(args, body, &name, source)).then_some(name)
}

/// Whether every mention of `len` in the file calls it, and none defines it.
/// A parameter, a local, a loop target or an inner function of that name would
/// make the guard measure something else. A bare mention that only passes the
/// builtin on is refused too.
fn only_calls_len(source: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    source.match_indices("len").all(|(at, name)| {
        let (before, after) = (&source[..at], &source[at + name.len()..]);
        if before.ends_with(word) || after.starts_with(word) {
            return true;
        }
        let keyword = before.trim_end().rsplit(|c| !word(c)).next();
        after.trim_start().starts_with('(') && !matches!(keyword, Some("def" | "class"))
    })
}

/// The byte at which the 1-based `line` starts.
fn line_start(source: &str, line: usize) -> Option<usize> {
    source
        .split_inclusive('\n')
        .scan(0, |at, text| {
            let start = *at;
            *at += text.len();
            Some(start)
        })
        .nth(line.checked_sub(1)?)
}

fn covers(range: TextRange, at: usize) -> bool {
    usize::from(range.start()) <= at && at < usize::from(range.end())
}

/// The function whose own body holds the line starting at `at`.
fn innermost_function(statements: &[Stmt], at: usize) -> Option<(&ast::Arguments, &[Stmt])> {
    let mut found = None;
    collect_innermost(statements, at, &mut found);
    found
}

fn collect_innermost<'a>(
    statements: &'a [Stmt],
    at: usize,
    found: &mut Option<(&'a ast::Arguments, &'a [Stmt])>,
) {
    for stmt in statements.iter().filter(|stmt| covers(stmt.range(), at)) {
        match stmt {
            Stmt::FunctionDef(function) => *found = Some((&function.args, &function.body)),
            Stmt::AsyncFunctionDef(function) => *found = Some((&function.args, &function.body)),
            Stmt::ClassDef(_) => *found = None,
            _ => {}
        }
        for suite in suites(stmt) {
            collect_innermost(suite, at, found);
        }
    }
}

/// The statement suites directly inside `stmt`.
fn suites(stmt: &Stmt) -> Vec<&[Stmt]> {
    match stmt {
        Stmt::FunctionDef(stmt) => vec![&stmt.body],
        Stmt::AsyncFunctionDef(stmt) => vec![&stmt.body],
        Stmt::ClassDef(stmt) => vec![&stmt.body],
        Stmt::If(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::For(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::AsyncFor(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::While(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::With(stmt) => vec![&stmt.body],
        Stmt::AsyncWith(stmt) => vec![&stmt.body],
        Stmt::Try(stmt) => {
            let mut all: Vec<&[Stmt]> = vec![&stmt.body, &stmt.orelse, &stmt.finalbody];
            all.extend(
                stmt.handlers
                    .iter()
                    .map(|ast::ExceptHandler::ExceptHandler(handler)| handler.body.as_slice()),
            );
            all
        }
        _ => Vec::new(),
    }
}

/// The simple statement on the edited line when it is the first one under
/// `if len(<name>) == 1:`, with that name. A later statement could follow one
/// that changes the list.
fn guarded_statement(body: &[Stmt], start: usize, end: usize) -> Option<(String, &Stmt)> {
    let on_line = |stmt: &&Stmt| {
        usize::from(stmt.range().start()) < end && usize::from(stmt.range().end()) > start
    };
    let stmt = body.iter().find(on_line)?;
    if let Stmt::If(branch) = stmt
        && let [first, ..] = branch.body.as_slice()
        && on_line(&first)
        && matches!(
            first,
            Stmt::Return(_)
                | Stmt::Assign(_)
                | Stmt::AnnAssign(_)
                | Stmt::AugAssign(_)
                | Stmt::Expr(_)
        )
        && let Some(name) = one_element_guard(&branch.test)
    {
        return Some((name, first));
    }
    suites(stmt)
        .into_iter()
        .find_map(|suite| guarded_statement(suite, start, end))
}

/// The name in `len(<name>) == 1`, either way round, alone or joined to other
/// conditions by `and`. A condition after it runs before the edited line and
/// could change the list, so it may only read names and constants.
fn one_element_guard(test: &Expr) -> Option<String> {
    match test {
        Expr::BoolOp(joined) if joined.op == BoolOp::And => {
            joined.values.iter().enumerate().find_map(|(at, value)| {
                let name = one_element_guard(value)?;
                joined.values[at + 1..]
                    .iter()
                    .all(only_reads)
                    .then_some(name)
            })
        }
        Expr::Compare(compare) => {
            let ([CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
            else {
                return None;
            };
            match (measured_name(&compare.left), measured_name(right)) {
                (Some(name), None) if integer(right) == Some(1) => Some(name),
                (None, Some(name)) if integer(&compare.left) == Some(1) => Some(name),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether a condition runs no code that could reach the list.
fn only_reads(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) | Expr::Constant(_) => true,
        Expr::Attribute(read) => only_reads(&read.value),
        Expr::UnaryOp(negated) => only_reads(&negated.operand),
        Expr::BoolOp(joined) => joined.values.iter().all(only_reads),
        Expr::Compare(compare) => {
            only_reads(&compare.left) && compare.comparators.iter().all(only_reads)
        }
        _ => false,
    }
}

fn measured_name(expr: &Expr) -> Option<String> {
    let Expr::Call(call) = expr else {
        return None;
    };
    let (Expr::Name(callee), [Expr::Name(argument)], []) = (
        call.func.as_ref(),
        call.args.as_slice(),
        call.keywords.as_slice(),
    ) else {
        return None;
    };
    (callee.id.as_str() == "len").then(|| argument.id.to_string())
}

fn integer(expr: &Expr) -> Option<i32> {
    let Expr::Constant(constant) = expr else {
        return None;
    };
    match &constant.value {
        Constant::Int(value) => value.to_string().parse().ok(),
        _ => None,
    }
}

/// `0` or `-1` as an index.
fn index_of(slice: &Expr) -> Option<i32> {
    match slice {
        Expr::UnaryOp(negated) if negated.op == UnaryOp::USub => {
            (integer(&negated.operand)? == 1).then_some(-1)
        }
        _ => (integer(slice)? == 0).then_some(0),
    }
}

/// The one subscript of `name` in `statement`, when the statement reads the
/// name nowhere else. Any call that does not hold the subscript may run first
/// and change the list under another name, so it refuses.
fn only_read_of(statement: &Stmt, name: &str) -> Option<ExprSubscript> {
    let mut reads = 0;
    let mut subscript: Option<ExprSubscript> = None;
    let mut runs = Vec::new();
    visit_exprs_in_statements(std::slice::from_ref(statement), &mut |expr| match expr {
        Expr::Name(read) if read.id.as_str() == name => reads += 1,
        Expr::Subscript(item)
            if item.ctx == ast::ExprContext::Load
                && matches!(item.value.as_ref(), Expr::Name(read) if read.id.as_str() == name) =>
        {
            subscript = Some(item.clone());
        }
        Expr::Call(_) | Expr::Await(_) | Expr::Yield(_) | Expr::YieldFrom(_) => {
            runs.push(byte_range(expr));
        }
        _ => {}
    });
    subscript.filter(|item| {
        let read = byte_range(item);
        reads == 1
            && runs
                .iter()
                .all(|run| run.start <= read.start && read.end <= run.end)
    })
}

/// Whether the function binds `name` once, to a list it builds itself, and no
/// inner function, class or lambda spells the name.
fn holds_a_local_list(args: &ast::Arguments, body: &[Stmt], name: &str, source: &str) -> bool {
    let parameter = args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.as_str())
        .chain(args.vararg.iter().map(|arg| arg.arg.as_str()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.as_str()))
        .any(|parameter| parameter == name);
    if parameter || !scope_binds_once(body, name) {
        return false;
    }
    let is_name = |target: &Expr| matches!(target, Expr::Name(bound) if bound.id.as_str() == name);
    let is_list = |value: &Expr| matches!(value, Expr::List(_) | Expr::ListComp(_));
    let spells_name = |range: &dyn Fn() -> std::ops::Range<usize>| {
        source
            .get(range())
            .is_none_or(|text| mentions_identifier(text, name))
    };
    let (mut list, mut shared) = (false, false);
    visit_statements(body, &mut |stmt| match stmt {
        Stmt::Assign(assign) => {
            list |= matches!(assign.targets.as_slice(), [target] if is_name(target))
                && is_list(&assign.value);
        }
        Stmt::AnnAssign(assign) => {
            list |= is_name(&assign.target) && assign.value.as_deref().is_some_and(is_list);
        }
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {
            shared |= spells_name(&|| byte_range(stmt));
        }
        Stmt::Global(global) => shared |= global.names.iter().any(|bound| bound.as_str() == name),
        Stmt::Nonlocal(outer) => shared |= outer.names.iter().any(|bound| bound.as_str() == name),
        _ => {}
    });
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Lambda(lambda) = expr {
            shared |= spells_name(&|| byte_range(lambda));
        }
    });
    list && !shared
}

fn byte_range(node: &impl Ranged) -> std::ops::Range<usize> {
    usize::from(node.start())..usize::from(node.end())
}

#[cfg(test)]
mod tests;

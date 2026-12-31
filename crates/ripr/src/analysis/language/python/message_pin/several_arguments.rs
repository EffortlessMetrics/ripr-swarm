//! A changed message of a `raise` with several arguments (#22772).
//!
//! `raise ValueError("invalid statement", s)` shows its message among the
//! other arguments (`('invalid statement', 'x')`), and a class of the project
//! puts it into a text of its own. Either way the other arguments are unknown
//! text around the message, so it is read with one [`HOLE`] on each side: a
//! `match=` pattern found inside both messages does not notice the edit.

use super::{HOLE, mentions, message_expr};
use crate::analysis::language::python::module_constants::visit_statements;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{
    SourceText, line_for_range_end, line_for_range_start,
};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// One changed message argument of a `raise` whose other arguments are kept.
pub(super) struct ArgumentMessage {
    pub(super) exception: String,
    /// The messages, each with one [`HOLE`] on both sides.
    pub(super) old: String,
    pub(super) new: String,
    /// The first line of the `raise`.
    pub(super) raise_line: usize,
}

/// The edit of `line` when it changes the text of one argument of a `raise`
/// with several, and nothing else of that statement.
pub(super) fn argument_message(
    line_text: &str,
    old_line_text: &str,
    source: Option<&str>,
    line: usize,
) -> Option<ArgumentMessage> {
    let quoted = |line: &str| line.contains(['"', '\'']);
    let source = source.filter(|_| quoted(line_text) && quoted(old_line_text))?;
    let mut lines: Vec<&str> = source.lines().collect();
    let changed = lines.get_mut(line.checked_sub(1)?)?;
    if changed.trim() != line_text.trim() {
        return None;
    }
    *changed = old_line_text;
    let new = raise_at(source, line)?;
    let old = raise_at(&lines.join("\n"), line)?;
    if (new.start, new.end) != (old.start, old.end)
        || new.frame != old.frame
        || new.arguments.len() < 2
        || new.arguments.len() != old.arguments.len()
    {
        return None;
    }
    let mut edits = old
        .arguments
        .iter()
        .zip(&new.arguments)
        .filter(|(old, new)| old.text != new.text);
    let (before, after) = edits.next()?;
    if edits.next().is_some() || !(before.on_line && after.on_line) {
        return None;
    }
    let (before, after) = (before.message.as_ref()?, after.message.as_ref()?);
    if before.holes != after.holes {
        return None;
    }
    let shown = |message: &super::Message| {
        shown_as_written(message).then(|| format!("{HOLE}{}{HOLE}", message.text))
    };
    Some(ArgumentMessage {
        exception: new.exception,
        old: shown(before)?,
        new: shown(after)?,
        raise_line: new.start,
    })
}

/// Whether a test names what a `with ... as name:` of a raise check caught
/// anywhere else, as `assert caught.value.args == (...)` does.
pub(super) fn reads_caught_exception(test_body: &str) -> bool {
    test_body
        .lines()
        .map(str::trim_start)
        .filter(|line| {
            ["with ", "async with ", ")"]
                .iter()
                .any(|start| line.starts_with(start))
                || line.contains("aises")
        })
        .flat_map(|line| line.split(" as ").skip(1))
        .any(|rest| {
            let name = rest
                .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
                .find(|word| !word.is_empty())
                .unwrap_or_default();
            !name.is_empty() && mentions(test_body, name) > 1
        })
}

/// Whether the message reads the same inside `str()` of the argument tuple,
/// which shows each argument by its `repr`: no character of it is escaped.
fn shown_as_written(message: &super::Message) -> bool {
    let has = |quote: char| message.text.contains(quote);
    let quotes_kept = if message.holes.is_empty() {
        !(has('\'') && has('"'))
    } else {
        !has('\'') && !has('"')
    };
    quotes_kept
        && message.text.chars().all(|ch| {
            ch == HOLE || ch == ' ' || ch.is_alphanumeric() || (ch != '\\' && ch.is_ascii_graphic())
        })
}

struct Argument {
    /// The argument as written, with the name of a keyword.
    text: String,
    message: Option<super::Message>,
    /// It stands on the changed line alone.
    on_line: bool,
}

struct RaiseCall {
    start: usize,
    end: usize,
    exception: String,
    /// The raised class and the cause, as written.
    frame: (String, Option<String>),
    arguments: Vec<Argument>,
}

/// The `raise Exc(...)` that covers `line`.
fn raise_at(source: &str, line: usize) -> Option<RaiseCall> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return None;
    };
    let text = SourceText::new(source);
    let mut found = None;
    visit_statements(&module.body, &mut |stmt| {
        if let Stmt::Raise(raise) = stmt
            && line_for_range_start(&text, raise.range) <= line
            && line <= line_for_range_end(&text, raise.range)
        {
            found = read_raise(source, &text, raise, line);
        }
    });
    found
}

fn read_raise(
    source: &str,
    text: &SourceText<'_>,
    raise: &ast::StmtRaise,
    line: usize,
) -> Option<RaiseCall> {
    let Expr::Call(call) = raise.exc.as_deref()? else {
        return None;
    };
    let written = |expr: &Expr| {
        let range = expr.range();
        source
            .get(usize::from(range.start())..usize::from(range.end()))
            .map(str::to_string)
    };
    let argument = |name: Option<&str>, expr: &Expr| {
        let shown = written(expr)?;
        Some(Argument {
            text: match name {
                Some(name) => format!("{name}={shown}"),
                None => shown,
            },
            message: message_expr(expr),
            on_line: line_for_range_start(text, expr.range()) == line
                && line_for_range_end(text, expr.range()) == line,
        })
    };
    let mut arguments = Vec::new();
    for value in &call.args {
        arguments.push(argument(None, value)?);
    }
    for keyword in &call.keywords {
        let name = keyword.arg.as_ref().map_or("**", |name| name.as_str());
        arguments.push(argument(Some(name), &keyword.value)?);
    }
    Some(RaiseCall {
        start: line_for_range_start(text, raise.range),
        end: line_for_range_end(text, raise.range),
        exception: super::super::expr_full_name(&call.func)?,
        frame: (
            written(&call.func)?,
            match raise.cause.as_deref() {
                Some(cause) => Some(written(cause)?),
                None => None,
            },
        ),
        arguments,
    })
}

#[cfg(test)]
mod tests;

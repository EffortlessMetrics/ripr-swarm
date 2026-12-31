//! #23563: a change on one line of a returned expression written over several
//! lines.
//!
//! `rustfmt` breaks a method chain before each `.`, so a changed `.map(|x| x *
//! 3)` reaches the readers as that piece alone. They compare the old and the
//! new returned expression, which they know from a function whose tail stands
//! on one line. This module writes the owner, the probe and the diff that way.
//! Blank lines take the place of the joined ones, so every other line keeps
//! its number.

use super::removed_owner_lines::one_line_text;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::facts::FunctionSummary;
use crate::analysis::syntax::{parse_clean_source_file, ra::summarize_file_with_parser};
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, ast};

/// A change read as if the owner's tail stood on one line.
pub(in crate::analysis) struct OneLineTail {
    pub(in crate::analysis) probe: Probe,
    pub(in crate::analysis) owner: FunctionSummary,
    pub(in crate::analysis) changed: ChangedFile,
    /// The added line of `changed` that holds the tail.
    pub(in crate::analysis) line: ChangedLine,
}

/// `probe` on one line, when the diff replaces exactly one line of `owner` and
/// that line is one piece of the owner's wrapped tail, in both versions.
///
/// `None` for a tail with a block, a `match`, an `if`, a loop or an early exit
/// in it, or with `&&` or `||` outside a closure: such a tail runs only in
/// part, and its lines are judged one by one.
pub(in crate::analysis) fn one_line_tail(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
) -> Option<OneLineTail> {
    let line = probe.location.line;
    if probe.family != ProbeFamily::ReturnValue || line <= owner.start_line {
        return None;
    }
    let inside =
        |line: &ChangedLine| (owner.start_line..=owner.end_line).contains(&line.new_side_line);
    let mut added = changed.added_lines.iter().filter(|line| inside(line));
    let mut removed = changed.removed_lines.iter().filter(|line| inside(line));
    let (Some(new_line), None, Some(old_line), None) =
        (added.next(), added.next(), removed.next(), removed.next())
    else {
        return None;
    };
    if new_line.new_side_line != line || old_line.new_side_line != line {
        return None;
    }
    let at = line - owner.start_line;
    let mut lines: Vec<&str> = owner.body.lines().collect();
    if lines.get(at)?.trim() != new_line.text.trim() {
        return None;
    }
    let new = joined_tail(&owner.body, at)?;
    *lines.get_mut(at)? = &old_line.text;
    let old = joined_tail(&lines.join("\n"), at)?;
    if old.first != new.first || old.indent != new.indent {
        return None;
    }

    let tail_line = owner.start_line + new.first;
    let moved = line - tail_line;
    let one_line = |text: &str| format!("{}{text}", new.indent);
    let mut joined_change = changed.clone();
    for change in &mut joined_change.added_lines {
        if inside(change) {
            change.line = tail_line;
            change.new_side_line = tail_line;
            change.text = one_line(&new.text);
        }
    }
    for change in &mut joined_change.removed_lines {
        if inside(change) {
            change.line = change.line.checked_sub(moved)?;
            change.new_side_line = tail_line;
            change.text = one_line(&old.text);
        }
    }
    let line = joined_change
        .added_lines
        .iter()
        .find(|line| inside(line))?
        .clone();

    let mut joined_probe = probe.clone();
    joined_probe.location.line = tail_line;
    joined_probe.expression = new.text.clone();
    joined_probe.before = Some(old.text);
    joined_probe.after = Some(new.text);
    Some(OneLineTail {
        probe: joined_probe,
        owner: joined_owner(owner, new.body)?,
        changed: joined_change,
        line,
    })
}

/// `owner` with `body`, whose facts are read again from that text.
fn joined_owner(owner: &FunctionSummary, body: String) -> Option<FunctionSummary> {
    let facts = summarize_file_with_parser(&owner.file, &body).ok()?;
    let read = facts
        .functions
        .into_iter()
        .find(|function| function.start_line == 1 && function.name == owner.name)?;
    if facts.used_lexical_fallback {
        return None;
    }
    let above = owner.start_line.checked_sub(1)?;
    let mut joined = owner.clone();
    joined.body = body.into();
    joined.calls = read.calls;
    joined.returns = read.returns;
    joined.literals = read.literals;
    for call in &mut joined.calls {
        call.line += above;
    }
    for returned in &mut joined.returns {
        returned.line += above;
    }
    for literal in &mut joined.literals {
        literal.line += above;
    }
    Some(joined)
}

struct JoinedTail {
    /// The tail on one line, without its comments.
    text: String,
    /// The owner with that tail, blank lines in place of the joined ones.
    body: String,
    /// The tail's first line, counted from the owner's first line.
    first: usize,
    /// The spaces before the tail.
    indent: String,
}

/// The tail of the owner `body` on one line, when it spans several lines, the
/// line `at` is one of them and nothing in it runs only at times.
fn joined_tail(body: &str, at: usize) -> Option<JoinedTail> {
    let parse = parse_clean_source_file(body)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let tail = function.body()?.stmt_list()?.tail_expr()?;
    if !matches!(
        tail,
        ast::Expr::MethodCallExpr(_) | ast::Expr::CallExpr(_) | ast::Expr::BinExpr(_)
    ) || tail.syntax().descendants().any(|node| {
        matches!(
            node.kind(),
            SyntaxKind::BLOCK_EXPR
                | SyntaxKind::MATCH_EXPR
                | SyntaxKind::IF_EXPR
                | SyntaxKind::WHILE_EXPR
                | SyntaxKind::FOR_EXPR
                | SyntaxKind::LOOP_EXPR
                | SyntaxKind::RETURN_EXPR
                | SyntaxKind::TRY_EXPR
        )
    }) || joins_conditions(tail.syntax())
    {
        return None;
    }
    let range = tail.syntax().text_range();
    let (start, end) = (usize::from(range.start()), usize::from(range.end()));
    let (before, whole, after) = (body.get(..start)?, body.get(start..end)?, body.get(end..)?);
    let first = before.matches('\n').count();
    let joined_lines = whole.matches('\n').count();
    if joined_lines == 0 || !(first..=first + joined_lines).contains(&at) {
        return None;
    }
    let indent = before.rsplit('\n').next()?;
    if !indent.trim().is_empty() || !after.starts_with('\n') {
        return None;
    }
    let text = one_line_text(tail.syntax())?;
    Some(JoinedTail {
        body: format!("{before}{text}{}{after}", "\n".repeat(joined_lines)),
        indent: indent.to_string(),
        text,
        first,
    })
}

/// Whether `&&` or `||` decides in `tail` itself what runs. One inside a
/// closure decides for one item only, which the one-line readers know.
fn joins_conditions(tail: &SyntaxNode) -> bool {
    tail.descendants()
        .filter_map(ast::BinExpr::cast)
        .filter(|binary| matches!(binary.op_kind(), Some(ast::BinaryOp::LogicOp(_))))
        .any(|binary| {
            !binary
                .syntax()
                .ancestors()
                .take_while(|node| node != tail)
                .any(|node| node.kind() == SyntaxKind::CLOSURE_EXPR)
        })
}

#[cfg(test)]
mod tests;

//! Which removed lines of an owner could have decided what the old owner
//! returned (#20644).
//!
//! A whole-body tail is read from the new owner alone, so a deleted early
//! return, or a deleted `let` the old tail read, leaves the old return
//! unknown. A deleted comment, print or unused `let` does not: the old owner
//! returned its old tail. That old tail may still agree with the new one at
//! every tested input, so [`one_line_tail_change`] hands the change to the
//! readers that compare the two versions of a one-line change.

use super::propagation_witness::changes_whole_body_tail;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::facts::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{AstNode, AstToken, SyntaxKind, SyntaxNode, SyntaxToken, ast, ast::HasName};

const PRINT_MACROS: [&str; 4] = ["println", "eprintln", "print", "eprint"];
const LEVEL_MACROS: [&str; 5] = ["trace", "debug", "info", "warn", "error"];

/// `probe` and `changed` with the change of `owner`'s whole-body tail written
/// as the one-line replacement it is: the removed lines that cannot decide
/// the old return are left out, and a wrapped old tail is put on one line.
/// The readers of a one-line change then compare the old and new tails.
///
/// `None` when the diff already replaces one line, adds another line inside
/// the owner, or removes a line that may have decided the old return.
pub(in crate::analysis) fn one_line_tail_change(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
) -> Option<(Probe, ChangedFile)> {
    if probe.family != ProbeFamily::ReturnValue || probe.location.line <= owner.start_line {
        return None;
    }
    let inside =
        |line: &ChangedLine| (owner.start_line..=owner.end_line).contains(&line.new_side_line);
    let mut added = changed.added_lines.iter().filter(|line| inside(line));
    let (Some(new_line), None) = (added.next(), added.next()) else {
        return None;
    };
    let removed: Vec<&ChangedLine> = changed
        .removed_lines
        .iter()
        .filter(|line| inside(line))
        .collect();
    let last = *removed.last()?;
    if new_line.new_side_line != probe.location.line
        || removed.len() < 2
        || removed
            .iter()
            .any(|line| line.new_side_line == owner.start_line)
        || !changes_whole_body_tail(probe, owner)
    {
        return None;
    }
    let texts: Vec<&str> = removed.iter().map(|line| line.text.as_str()).collect();
    let tail = old_tail_after_inert_lines(&texts, &owner.body)?;
    let above = removed_lines_above(&tail)?;
    let old_tail = one_line_text(&tail)?;
    let indent_end = new_line.text.len() - new_line.text.trim_start().len();
    // The other removed lines leave the old file, so the old tail and every
    // removed line below it move up. Readers rebuild the old file from these
    // numbers.
    let dropped = removed.len() - 1;
    let old_end = last.line;
    let old_line = ChangedLine {
        // The tail moves by the lines left out above it only: a kept line
        // may stand between it and the last removed one (#21972).
        line: removed.get(above)?.line.checked_sub(above)?,
        text: format!("{}{old_tail}", new_line.text.get(..indent_end)?),
        new_side_line: new_line.new_side_line,
    };
    let mut one_line = changed.clone();
    let at = one_line.removed_lines.iter().position(&inside)?;
    one_line.removed_lines.retain(|line| !inside(line));
    for line in &mut one_line.removed_lines {
        if line.line > old_end {
            line.line -= dropped;
        }
    }
    one_line.removed_lines.insert(at, old_line);
    let mut probe = probe.clone();
    probe.before = Some(old_tail);
    Some((probe, one_line))
}

/// Whether `probe` changes a tail that is the whole body of `owner` while the
/// diff also removes a line of `owner` that could have decided its old
/// return, or leaves the old tail uncompared. `changed` is the change
/// [`one_line_tail_change`] answers, when it answers one.
///
/// Only lines of the old body count ([`removed_body_lines`]).
pub(in crate::analysis) fn whole_body_tail_lost_its_old_return(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
) -> bool {
    if probe.location.line <= owner.start_line || !changes_whole_body_tail(probe, owner) {
        return false;
    }
    let removed = removed_body_lines(owner, changed);
    // Several removed lines that [`one_line_tail_change`] did not write as one
    // (the new tail is wrapped too, or the signature changed with it) leave
    // the old tail compared with nothing.
    match removed.as_slice() {
        [] => false,
        [old] => old_tail_after_inert_lines(&[old], &owner.body).is_none(),
        _ => true,
    }
}

/// The lines the diff removes from the old body of `owner`.
///
/// A removed line placed at the owner's first line may belong to the item
/// before it (a hunk that rewrites several one-line functions places every
/// removed line at the first new line). It is the owner's when it follows the
/// removed line that declares the owner, up to the brace that closes it.
fn removed_body_lines<'a>(owner: &FunctionSummary, changed: &'a ChangedFile) -> Vec<&'a str> {
    let at = |line: usize| {
        changed
            .removed_lines
            .iter()
            .filter(move |removed| removed.new_side_line == line)
            .map(|removed| removed.text.as_str())
    };
    let mut lines = Vec::new();
    let mut beside_header = at(owner.start_line);
    if let Some(header) = beside_header.find(|text| declares(text, &owner.name)) {
        let indent = header.len() - header.trim_start().len();
        lines.extend(beside_header.take_while(|text| {
            text.trim() != "}" || text.len() - text.trim_start().len() != indent
        }));
    }
    lines.extend((owner.start_line + 1..=owner.end_line).flat_map(at));
    lines
}

/// Whether `text` is a line that declares a function named `name`.
fn declares(text: &str, name: &str) -> bool {
    text.split_once("fn ").is_some_and(|(_, rest)| {
        rest.strip_prefix(name)
            .is_some_and(|after| after.starts_with(['(', '<']))
    })
}

/// The old tail when `removed`, the lines the diff removes inside an owner
/// whose new body is one tail, are that tail with nothing before it that
/// could return, end or change its value. Lines that do not read as whole
/// statements and one tail are not established, and answer `None`.
/// `owner` is the new owner's text: a line of a wrapped tail that the diff
/// keeps is not in `removed`, and may read a removed `let`.
fn old_tail_after_inert_lines(removed: &[&str], owner: &str) -> Option<SyntaxNode> {
    let source = format!("fn old() {{\n{}\n}}\n", removed.join("\n"));
    let parse = parse_clean_source_file(&source)?;
    let mut items = parse.tree().syntax().children();
    let (Some(item), None) = (items.next(), items.next()) else {
        return None;
    };
    let list = ast::Fn::cast(item)?.body()?.stmt_list()?;
    let tail = list.tail_expr()?.syntax().clone();
    if tail.descendants().any(|node| hides_its_value(&node)) {
        return None;
    }
    list.statements()
        .all(|statement| statement_is_inert(&statement, &tail, owner))
        .then_some(tail)
}

/// How many of the removed lines [`old_tail_after_inert_lines`] read stand
/// above the line `tail` starts on.
fn removed_lines_above(tail: &SyntaxNode) -> Option<usize> {
    let source = tail.ancestors().last()?.text().to_string();
    let before = source.get(..usize::from(tail.text_range().start()))?;
    // The first line of the source is the `fn old() {` put around them.
    before.matches('\n').count().checked_sub(1)
}

/// An expression whose value the readers of a one-line change do not
/// evaluate for every owner: it picks a branch, runs statements or leaves early, so it may
/// return the new tail's value at a tested input.
fn hides_its_value(node: &SyntaxNode) -> bool {
    match node.kind() {
        SyntaxKind::IF_EXPR
        | SyntaxKind::MATCH_EXPR
        | SyntaxKind::CLOSURE_EXPR
        | SyntaxKind::RETURN_EXPR
        | SyntaxKind::LOOP_EXPR
        | SyntaxKind::WHILE_EXPR
        | SyntaxKind::FOR_EXPR => true,
        _ => {
            ast::StmtList::cast(node.clone()).is_some_and(|list| list.statements().next().is_some())
        }
    }
}

/// `tail` on one line, without its comments. `None` when a token itself spans
/// lines (a string literal), whose text one line cannot hold.
pub(super) fn one_line_text(tail: &SyntaxNode) -> Option<String> {
    let mut text = String::new();
    let mut gap = false;
    for token in tokens(tail) {
        if ast::Comment::can_cast(token.kind()) || token.kind() == SyntaxKind::WHITESPACE {
            gap = true;
            continue;
        }
        if token.text().contains('\n') {
            return None;
        }
        // A wrapped method chain is written `value.method()` on one line.
        if gap && token.kind() != SyntaxKind::DOT {
            text.push(' ');
        }
        gap = false;
        text.push_str(token.text());
    }
    Some(text)
}

fn statement_is_inert(statement: &ast::Stmt, tail: &SyntaxNode, owner: &str) -> bool {
    match statement {
        ast::Stmt::ExprStmt(statement) => match statement.expr() {
            Some(ast::Expr::MacroExpr(expr)) => {
                expr.macro_call().is_some_and(|call| print_is_inert(&call))
            }
            _ => false,
        },
        ast::Stmt::LetStmt(statement) => {
            let Some(ast::Pat::IdentPat(pattern)) = statement.pat() else {
                return false;
            };
            let (Some(name), Some(value), None) = (
                pattern.name(),
                statement.initializer(),
                statement.let_else(),
            ) else {
                return false;
            };
            value_is_plain(value.syntax())
                && !owner.contains(name.text())
                && !tokens(tail).any(|token| mentions(&token, name.text()))
        }
        ast::Stmt::Item(_) => false,
    }
}

/// `println!(..)` and its siblings, `log::info!(..)` and `tracing::info!(..)`.
/// A bare `info!` may be any macro, one that returns included.
fn print_is_inert(call: &ast::MacroCall) -> bool {
    let Some(path) = call.path().map(|path| path.syntax().text().to_string()) else {
        return false;
    };
    let known = PRINT_MACROS.contains(&path.as_str())
        || path
            .strip_prefix("log::")
            .or_else(|| path.strip_prefix("tracing::"))
            .is_some_and(|level| LEVEL_MACROS.contains(&level));
    // Arguments that call, assign, return or hold a block may do more than
    // print. The macro's own delimiters are the first and last token.
    known
        && call.token_tree().is_some_and(|tree| {
            let arguments: Vec<_> = tokens(tree.syntax()).collect();
            arguments
                .get(1..arguments.len().saturating_sub(1))
                .is_some_and(|inner| inner.iter().all(token_is_plain))
        })
}

fn value_is_plain(value: &SyntaxNode) -> bool {
    tokens(value).all(|token| token_is_plain(&token))
}

/// A token of an expression that only reads: no call, block, index, macro,
/// assignment or jump.
fn token_is_plain(token: &SyntaxToken) -> bool {
    !matches!(
        token.kind(),
        SyntaxKind::L_PAREN
            | SyntaxKind::L_CURLY
            | SyntaxKind::L_BRACK
            | SyntaxKind::BANG
            | SyntaxKind::QUESTION
            | SyntaxKind::PIPE
            | SyntaxKind::SLASH
            | SyntaxKind::PERCENT
            | SyntaxKind::RETURN_KW
            | SyntaxKind::BREAK_KW
            | SyntaxKind::CONTINUE_KW
            | SyntaxKind::MUT_KW
    )
}

/// Whether `token` names `name`, inline format arguments included.
fn mentions(token: &SyntaxToken, name: &str) -> bool {
    match token.kind() {
        SyntaxKind::STRING => token.text().contains(name),
        _ => token.text() == name,
    }
}

fn tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
}

#[cfg(test)]
mod tests;

//! #20297: an unresolved boundary operand that a loop binds.
//!
//! `for (idx, line) in s.split_terminator('\n').enumerate() { if idx > 0 {`
//! compares a value the loop makes anew on each pass. No test input maps to
//! it directly, so the usual advice (pass literal inputs on each side of the
//! boundary) does not apply: the tests may already pass literals. The reason
//! names the loop instead, and the summary ends in what the user can do.
//!
//! Wording only. The finding's class, stop reason and every decision stay
//! as they are; this module answers one syntactic question and fails to the
//! existing wording whenever the owner does not parse, the operand's
//! leading name is not bound by a `for` or `while let` pattern, or the
//! changed comparison (`at_line`, 0-based in `owner_body`) is outside that
//! loop's body or `while let` condition scope (#20610).

use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, Parse, SourceFile, TextRange, TextSize,
    ast::{self, HasLoopBody, HasName},
};

/// The words every loop reason carries; the infection summary reads them
/// to choose its closing advice.
pub(in crate::analysis::classify) const LOOP_BOUND_MARK: &str = "bound by a loop";

/// Whether the leading name of `operand` (`idx`, or `line` in
/// `line.trim().is_empty()`) is bound by a `for` pattern or a `while let`
/// pattern in `owner_body`, and `at_line` lies in that binding's scope.
///
/// `at_line` is zero-based within `owner_body` (the same basis as
/// `probe.location.line - owner.start_line`).
pub(super) fn operand_is_loop_bound(owner_body: &str, operand: &str, at_line: usize) -> bool {
    let operand = operand.trim().trim_start_matches(['!', '*', '&', '(']);
    let Some(name) = operand
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .next()
        .filter(|name| !name.is_empty() && !name.starts_with(|ch: char| ch.is_ascii_digit()))
    else {
        return false;
    };
    // A path (`Kind::Word`) or a call (`width(..)`) is not a binding read.
    let rest = operand[name.len()..].trim_start();
    if rest.starts_with("::") || rest.starts_with('(') || rest.starts_with('!') {
        return false;
    }
    let Some(parsed) = parse_owner(owner_body) else {
        return false;
    };
    let effective_line = at_line.saturating_add(parsed.line_shift);
    parsed.parse.tree().syntax().descendants().any(|node| {
        if let Some(for_loop) = ast::ForExpr::cast(node.clone()) {
            return for_loop_bound_at_line(&parsed.text, effective_line, &for_loop, name);
        }
        ast::WhileExpr::cast(node).is_some_and(|while_loop| {
            while_let_bound_at_line(&parsed.text, effective_line, &while_loop, name)
        })
    })
}

struct ParsedOwner<'a> {
    parse: Parse<SourceFile>,
    text: std::borrow::Cow<'a, str>,
    line_shift: usize,
}

fn parse_owner(owner_body: &str) -> Option<ParsedOwner<'_>> {
    if let Some(parse) = parse_clean_source_file_memoized(owner_body) {
        return Some(ParsedOwner {
            parse,
            text: std::borrow::Cow::Borrowed(owner_body),
            line_shift: 0,
        });
    }
    let wrapped = format!("fn ripr_owner() {{\n{owner_body}\n}}");
    let parse = parse_clean_source_file_memoized(&wrapped)?;
    Some(ParsedOwner {
        parse,
        text: std::borrow::Cow::Owned(wrapped),
        line_shift: 1,
    })
}

fn for_loop_bound_at_line(text: &str, at_line: usize, for_loop: &ast::ForExpr, name: &str) -> bool {
    if !pattern_binds_name(for_loop.pat(), name) {
        return false;
    }
    if for_loop
        .iterable()
        .is_some_and(|iterable| line_within_range(text, at_line, iterable.syntax().text_range()))
    {
        return false;
    }
    for_loop
        .loop_body()
        .is_some_and(|body| line_within_range(text, at_line, body.syntax().text_range()))
}

fn while_let_bound_at_line(
    text: &str,
    at_line: usize,
    while_loop: &ast::WhileExpr,
    name: &str,
) -> bool {
    let Some(condition) = while_loop.condition() else {
        return false;
    };
    let binds = condition
        .syntax()
        .descendants()
        .chain(std::iter::once(condition.syntax().clone()))
        .filter_map(ast::LetExpr::cast)
        .any(|binding| pattern_binds_name(binding.pat(), name));
    if !binds {
        return false;
    }
    let in_condition = line_within_range(text, at_line, condition.syntax().text_range());
    let in_body = while_loop
        .loop_body()
        .is_some_and(|body| line_within_range(text, at_line, body.syntax().text_range()));
    in_condition || in_body
}

fn pattern_binds_name(pattern: Option<ast::Pat>, name: &str) -> bool {
    pattern.is_some_and(|pattern| {
        pattern
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .any(|ident| ident.name().is_some_and(|bound| bound.text() == name))
    })
}

fn line_at(text: &str, offset: TextSize) -> usize {
    text.as_bytes()[..usize::from(offset)]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
}

fn line_within_range(text: &str, line: usize, range: TextRange) -> bool {
    let start_line = line_at(text, range.start());
    let end_line = line_at(
        text,
        TextSize::from(u32::from(range.end()).saturating_sub(1)),
    );
    line >= start_line && line <= end_line
}

#[cfg(test)]
mod tests;

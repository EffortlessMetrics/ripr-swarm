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
//! existing wording whenever the owner does not parse or the operand's
//! leading name is not bound by a `for` or `while let` pattern.

use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasName},
};

/// The words every loop reason carries; the infection summary reads them
/// to choose its closing advice.
pub(in crate::analysis::classify) const LOOP_BOUND_MARK: &str = "bound by a loop";

/// Whether the leading name of `operand` (`idx`, or `line` in
/// `line.trim().is_empty()`) is bound by a `for` pattern or a `while let`
/// pattern in `owner_body`.
pub(super) fn operand_is_loop_bound(owner_body: &str, operand: &str) -> bool {
    let operand = operand.trim().trim_start_matches(['!', '*', '&', '(']);
    let name: &str = operand
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .next()
        .unwrap_or_default();
    if name.is_empty() || name.starts_with(|ch: char| ch.is_ascii_digit()) {
        return false;
    }
    // A path (`Kind::Word`) or a call (`width(..)`) is not a binding read.
    let rest = operand[name.len()..].trim_start();
    if rest.starts_with("::") || rest.starts_with('(') || rest.starts_with('!') {
        return false;
    }
    let Some(parse) = parse_clean_source_file_memoized(owner_body).or_else(|| {
        parse_clean_source_file_memoized(&format!("fn ripr_owner() {{\n{owner_body}\n}}"))
    }) else {
        return false;
    };
    let binds = |pattern: Option<ast::Pat>| {
        pattern.is_some_and(|pattern| {
            pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .any(|ident| ident.name().is_some_and(|bound| bound.text() == name))
        })
    };
    parse.tree().syntax().descendants().any(|node| {
        if let Some(for_loop) = ast::ForExpr::cast(node.clone()) {
            return binds(for_loop.pat());
        }
        ast::WhileExpr::cast(node).is_some_and(|while_loop| {
            while_loop.condition().is_some_and(|condition| {
                condition
                    .syntax()
                    .descendants()
                    .chain(std::iter::once(condition.syntax().clone()))
                    .filter_map(ast::LetExpr::cast)
                    .any(|binding| binds(binding.pat()))
            })
        })
    })
}

#[cfg(test)]
mod tests;

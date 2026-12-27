//! #18866: a read of one positional field of the owner's tuple-struct result.
//!
//! `impl Size { fn kb(n: u64) -> Size { Size(n * 1024, n + 1) } }` changes
//! only operand `1` of the constructor its body returns. A test that reads
//! `Size::kb(2).0` compares operand `0`, which holds the same value on both
//! versions, so the read observes nothing the diff moved. The type name the
//! assertion spells (`Size::kb`) shares a token with the changed line and
//! credited that coincidence as observation.
//!
//! This module names the positional operands a `return_value` probe on such a
//! constructor changed, and answers whether an assertion's compared operands
//! reach the owner's result only through `.K` reads of unchanged operands.
//! Static evidence only: it narrows credit, it never adds any. Every shape it
//! does not establish (a different constructor on the two sides, a changed
//! arity, a constructor that is not the owner's own type, a bound result, a
//! read of a changed operand, the result compared whole or passed on) keeps
//! today's reading.

use crate::analysis::classify::owner_value_sink::{macro_arguments, parse_expression};
use crate::analysis::extract::assertion_oracle_text;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{AstNode, ast, ast::HasArgList};

/// The operand positions a `return_value` probe changed in a tuple-struct
/// constructor `T(a, b, ..)` the owner returns.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ChangedTupleOperands {
    /// Positions whose text differs between the two versions. Never empty,
    /// and never every position.
    pub(super) changed: Vec<usize>,
}

/// The changed operand positions of `probe`, when it is a `return_value`
/// probe whose old and new expressions are each one call of the same
/// constructor path with the same number (two or more) of operands, and that
/// path names `Self` or the owner's impl type `impl_type`. `None` otherwise.
pub(super) fn changed_tuple_operands(
    probe: &Probe,
    impl_type: Option<&str>,
) -> Option<ChangedTupleOperands> {
    if !matches!(probe.family, ProbeFamily::ReturnValue) {
        return None;
    }
    changed_operands_of(probe.before.as_deref()?, &probe.expression, impl_type?)
}

fn changed_operands_of(before: &str, after: &str, impl_type: &str) -> Option<ChangedTupleOperands> {
    let (old_path, old_operands) = constructor_call(before)?;
    let (new_path, new_operands) = constructor_call(after)?;
    let named = new_path.rsplit("::").next()?;
    if old_path != new_path
        || (named != "Self" && named != impl_type)
        || old_operands.len() != new_operands.len()
        || new_operands.len() < 2
    {
        return None;
    }
    let changed: Vec<usize> = old_operands
        .iter()
        .zip(&new_operands)
        .enumerate()
        .filter(|(_, (old, new))| old != new)
        .map(|(position, _)| position)
        .collect();
    (!changed.is_empty() && changed.len() < new_operands.len())
        .then_some(ChangedTupleOperands { changed })
}

/// `T(a, b)` (optionally `return T(a, b);`) as its path and operand token
/// texts. The path's last segment must start with an
/// uppercase letter. A trailing comma (an element of an enclosing list) or
/// anything else around the call answers `None`.
fn constructor_call(text: &str) -> Option<(String, Vec<String>)> {
    let text = text.trim().trim_end_matches(';').trim_end();
    let text = text.strip_prefix("return ").unwrap_or(text).trim();
    let Some(ast::Expr::CallExpr(call)) = parse_expression(text) else {
        return None;
    };
    if call.syntax().text().to_string().trim() != text {
        return None;
    }
    let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
        return None;
    };
    let path = token_text(callee.syntax()).replace(' ', "");
    let last = path.rsplit("::").next()?;
    if !last.starts_with(|first: char| first.is_ascii_uppercase()) {
        return None;
    }
    let operands = call
        .arg_list()?
        .args()
        .map(|operand| token_text(operand.syntax()))
        .collect();
    Some((path, operands))
}

/// The node's tokens without whitespace and comments, one space apart, so
/// a respaced operand compares equal while a changed literal (whitespace
/// inside a string included) does not.
fn token_text(node: &ra_ap_syntax::SyntaxNode) -> String {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether the compared operands of `assertion_text` call `owner` at least
/// once, and every such call is read at once through `.K` for an operand
/// position `K` the diff did not change (`Size::kb(2).0`). Any other use of
/// an owner call (compared whole, a changed operand read, a method called on
/// it, passed to another call), or operands that do not parse, answer
/// `false`, which keeps the token reading.
pub(super) fn reads_only_unchanged_operands(
    assertion_text: &str,
    owner: &str,
    operands: &ChangedTupleOperands,
) -> bool {
    let Some(compared) = assertion_oracle_text(assertion_text) else {
        return false;
    };
    let Some(ast::Expr::MacroExpr(invocation)) = parse_expression(&compared) else {
        return false;
    };
    let Some(arguments) = invocation
        .macro_call()
        .and_then(|call| macro_arguments(&call))
    else {
        return false;
    };
    let mut unchanged_reads = 0usize;
    for argument in &arguments {
        let Some(expr) = parse_expression(argument) else {
            return false;
        };
        for node in expr.syntax().descendants() {
            let calls_owner = match ast::Expr::cast(node.clone()) {
                Some(ast::Expr::CallExpr(call)) => call.expr().is_some_and(|callee| {
                    matches!(&callee, ast::Expr::PathExpr(path)
                        if path.path().and_then(|path| path.segment())
                            .and_then(|segment| segment.name_ref())
                            .is_some_and(|name| name.text() == owner))
                }),
                Some(ast::Expr::MethodCallExpr(call)) => {
                    call.name_ref().is_some_and(|name| name.text() == owner)
                }
                _ => false,
            };
            if !calls_owner {
                continue;
            }
            match unchanged_projection(&node, operands) {
                Some(true) => unchanged_reads += 1,
                _ => return false,
            }
        }
    }
    unchanged_reads > 0
}

/// `Some(true)` when the owner call `node` is the base of a `.K` field read
/// whose `K` is an unchanged operand position, `Some(false)` for a changed
/// one, `None` for any other parent.
fn unchanged_projection(
    node: &ra_ap_syntax::SyntaxNode,
    operands: &ChangedTupleOperands,
) -> Option<bool> {
    let read = node.parent().and_then(ast::FieldExpr::cast)?;
    if read.expr()?.syntax() != node {
        return None;
    }
    let position: usize = read.name_ref()?.text().parse().ok()?;
    Some(!operands.changed.contains(&position))
}

#[cfg(test)]
mod tests;

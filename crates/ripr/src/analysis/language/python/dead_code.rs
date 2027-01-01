//! #19737: byte ranges of a test body that never run.
//!
//! A call written only in such a range is not a test input: it is no
//! boundary witness and supplies no call row. Statically dead here means
//! one of:
//!
//! - the body of an `if` or `while` whose condition is a falsy literal
//!   (`if False:`, `if 0:`, `while None:`), or the `else` arm of an `if`
//!   whose condition is a truthy literal;
//! - the statements after an unconditional `return`, `raise`, `break`,
//!   `continue` or test-framework skip/fail (`pytest.skip`, `self.skipTest`,
//!   ...) in the same block, or after a compound statement that always
//!   leaves the test (`with open(..): return`, #20209). A process exit
//!   (`sys.exit`) does not count, since tests often stub it to return.
//!
//! Any other condition is not evaluated, so a branch that may run keeps its
//! calls. Nested function and class bodies are left alone.

use super::exception_body_live::{
    live_body_prefix, raises_with_truncating_body, statement_is_compound,
};
use super::expr_full_name;
use super::oracles::constant_truth;
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use rustpython_parser::text_size::TextSize;

/// Dead ranges of `body`, as byte offsets from `base` (the start of the
/// test's text).
pub(super) fn dead_ranges(body: &[Stmt], base: TextSize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    walk(body, base, &mut out, false);
    out
}

/// Whether `offset` (from the start of the test's text) is in a dead range.
pub(super) fn is_dead(ranges: &[(usize, usize)], offset: usize) -> bool {
    ranges
        .iter()
        .any(|(start, end)| (*start..*end).contains(&offset))
}

fn walk_raises_or_full(
    items: &[ast::WithItem],
    body: &[Stmt],
    base: TextSize,
    out: &mut Vec<(usize, usize)>,
) {
    if raises_with_truncating_body(items) {
        walk_raises_live(body, base, out);
        return;
    }
    walk(body, base, out, false);
}

fn walk_raises_live(stmts: &[Stmt], base: TextSize, out: &mut Vec<(usize, usize)>) {
    let prefix = live_body_prefix(stmts);
    if !prefix.is_empty() {
        walk(prefix, base, out, true);
    }
    if prefix.len() < stmts.len() {
        let tail = &stmts[prefix.len()..];
        if prefix.is_empty()
            && let Some(first) = tail.first()
            && statement_is_compound(first)
            && match first {
                Stmt::If(if_stmt) => constant_truth(&if_stmt.test).is_none(),
                _ => false,
            }
        {
            walk(tail, base, out, false);
        } else {
            push_block(tail, base, out);
        }
    }
}

fn walk(stmts: &[Stmt], base: TextSize, out: &mut Vec<(usize, usize)>, raises_live: bool) {
    for (index, stmt) in stmts.iter().enumerate() {
        match stmt {
            Stmt::If(if_stmt) => match constant_truth(&if_stmt.test) {
                Some(true) => {
                    if raises_live {
                        walk_raises_live(&if_stmt.body, base, out);
                    } else {
                        walk(&if_stmt.body, base, out, raises_live);
                    }
                    push_block(&if_stmt.orelse, base, out);
                }
                Some(false) => {
                    push_block(&if_stmt.body, base, out);
                    walk(&if_stmt.orelse, base, out, raises_live);
                }
                None => {
                    walk(&if_stmt.body, base, out, raises_live);
                    walk(&if_stmt.orelse, base, out, raises_live);
                }
            },
            Stmt::While(while_stmt) => {
                if constant_truth(&while_stmt.test) == Some(false) {
                    push_block(&while_stmt.body, base, out);
                } else {
                    walk(&while_stmt.body, base, out, raises_live);
                }
                walk(&while_stmt.orelse, base, out, raises_live);
            }
            Stmt::For(for_stmt) => {
                walk(&for_stmt.body, base, out, raises_live);
                walk(&for_stmt.orelse, base, out, raises_live);
            }
            Stmt::AsyncFor(for_stmt) => {
                walk(&for_stmt.body, base, out, raises_live);
                walk(&for_stmt.orelse, base, out, raises_live);
            }
            Stmt::With(with_stmt) => {
                walk_raises_or_full(&with_stmt.items, &with_stmt.body, base, out)
            }
            Stmt::AsyncWith(with_stmt) => {
                walk_raises_or_full(&with_stmt.items, &with_stmt.body, base, out)
            }
            Stmt::Try(try_stmt) => {
                walk(&try_stmt.body, base, out, raises_live);
                for rustpython_parser::ast::ExceptHandler::ExceptHandler(handler) in
                    &try_stmt.handlers
                {
                    walk(&handler.body, base, out, raises_live);
                }
                walk(&try_stmt.orelse, base, out, raises_live);
                walk(&try_stmt.finalbody, base, out, raises_live);
            }
            Stmt::Match(match_stmt) => {
                for case in &match_stmt.cases {
                    walk(&case.body, base, out, raises_live);
                }
            }
            _ => {}
        }
        if leaves_block(stmt) {
            push_block(&stmts[index + 1..], base, out);
            return;
        }
    }
}

fn push_block(stmts: &[Stmt], base: TextSize, out: &mut Vec<(usize, usize)>) {
    let (Some(first), Some(last)) = (stmts.first(), stmts.last()) else {
        return;
    };
    let (Some(start), Some(end)) = (
        usize::from(first.range().start()).checked_sub(usize::from(base)),
        usize::from(last.range().end()).checked_sub(usize::from(base)),
    ) else {
        return;
    };
    out.push((start, end));
}

/// A statement after which the rest of its block never runs, including a
/// compound statement that always leaves the test (#20209).
fn leaves_block(stmt: &Stmt) -> bool {
    if super::oracles::compound_exit::compound_statement_leaves(stmt) {
        return true;
    }
    match stmt {
        Stmt::Return(_) | Stmt::Raise(_) | Stmt::Break(_) | Stmt::Continue(_) => true,
        Stmt::Expr(expr) => matches!(
            expr.value.as_ref(),
            Expr::Call(call) if expr_full_name(call.func.as_ref()).is_some_and(|name| matches!(
                name.as_str(),
                "pytest.skip" | "pytest.fail" | "pytest.xfail" | "self.skipTest" | "self.fail"
            ))
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests;

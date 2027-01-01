//! #17881: an owner-call argument the test computes from its own integer
//! locals still places the input. `x = 3; assert clamp(x + 2) == "ok"` calls
//! `clamp(5)` exactly as `assert clamp(5) == "ok"` does.
//!
//! Each name must be one [`test_local_literal`] binds to an integer literal
//! at the call. The names are respelled as their values and the closed
//! expression is read by `integer_expression.rs`, so `x + 2` folds exactly
//! where `3 + 2` does. Everything else (a call, a float, a division, an
//! unreadable name, an overflow) leaves the argument unread, as before.

use super::PythonTest;
use super::integer_expression::folded_integer;
use super::module_constants::walk_expr;
use super::test_local_literal::test_local_literal;
use crate::analysis::language::python::rustpython_substrate::{Parse, text_size::TextRange};
use rustpython_parser::ast::{Expr, Ranged};

/// The integer `text` evaluates to at the call whose argument list starts at
/// `call_start` in the test body, as canonical literal text, or None.
///
/// A bare name and an expression with no name are left to the readers that
/// already bind them.
pub(super) fn computed_integer(test: &PythonTest, text: &str, call_start: usize) -> Option<String> {
    let text = text.trim();
    let expression = Expr::parse(text, "<argument>").ok()?;
    if !matches!(expression, Expr::BinOp(_) | Expr::UnaryOp(_)) {
        return None;
    }
    let mut names: Vec<(TextRange, String)> = Vec::new();
    walk_expr(&expression, &mut |expr| {
        if let Expr::Name(name) = expr {
            names.push((name.range(), name.id.to_string()));
        }
    });
    if names.is_empty() {
        return None;
    }
    names.sort_by_key(|(range, _)| std::cmp::Reverse(range.start()));
    let mut closed = text.to_string();
    for (range, name) in names {
        let value =
            test_local_literal(test, &name, call_start).filter(|value| is_integer(value))?;
        closed.replace_range(std::ops::Range::<usize>::from(range), &format!("({value})"));
    }
    folded_integer(&closed)
}

/// Whether `literal` is a canonical integer literal, not a float, string or
/// bool.
fn is_integer(literal: &str) -> bool {
    let digits = literal.strip_prefix('-').unwrap_or(literal);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

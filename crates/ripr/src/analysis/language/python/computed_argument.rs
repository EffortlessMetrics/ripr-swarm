//! #17881: an owner-call argument the test computes from integers it spells
//! out still places the input. `x = 3; assert clamp(x + 2) == "ok"` calls
//! `clamp(5)` exactly as `assert clamp(5) == "ok"` does, so the activation
//! rules must read `5` instead of treating the call as one with no visible
//! input and leaving a boundary edit at `n < -1` credited.
//!
//! The reader folds one expression shape: integer literals and test locals
//! that [`test_local_literal`] binds to an integer literal, joined by `+`,
//! `-`, `*`, a sign and parentheses. Everything else (a call, a float, a
//! division, an unreadable name, an overflow) leaves the argument unread, as
//! before.

use super::PythonTest;
use super::test_local_literal::test_local_literal;
use rustpython_parser::ast::{self, Expr, Mod};
use rustpython_parser::{Mode, parse};

/// The integer `text` evaluates to at the call whose argument list starts at
/// `call_start` in the test body, as canonical literal text, or None.
///
/// A plain literal or a bare name is left to the readers that already bind
/// them, so this only answers for an expression that computes something.
pub(super) fn computed_integer_argument(
    test: &PythonTest,
    text: &str,
    call_start: Option<usize>,
) -> Option<String> {
    let Mod::Expression(expression) = parse(text.trim(), Mode::Expression, "<argument>").ok()?
    else {
        return None;
    };
    if !matches!(expression.body.as_ref(), Expr::BinOp(_) | Expr::UnaryOp(_)) {
        return None;
    }
    fold(expression.body.as_ref(), test, call_start).map(|value| value.to_string())
}

fn fold(expr: &Expr, test: &PythonTest, call_start: Option<usize>) -> Option<i128> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Int(value) => value.to_string().parse().ok(),
            _ => None,
        },
        Expr::Name(name) => integer_text(&test_local_literal(test, name.id.as_str(), call_start?)?),
        Expr::UnaryOp(unary) => {
            let operand = fold(&unary.operand, test, call_start)?;
            match unary.op {
                ast::UnaryOp::USub => operand.checked_neg(),
                ast::UnaryOp::UAdd => Some(operand),
                _ => None,
            }
        }
        Expr::BinOp(binary) => {
            let left = fold(&binary.left, test, call_start)?;
            let right = fold(&binary.right, test, call_start)?;
            match binary.op {
                ast::Operator::Add => left.checked_add(right),
                ast::Operator::Sub => left.checked_sub(right),
                ast::Operator::Mult => left.checked_mul(right),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A canonical integer literal's value; None for a float, string or bool.
fn integer_text(literal: &str) -> Option<i128> {
    let digits = literal.strip_prefix('-').unwrap_or(literal);
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| literal.parse().ok())
        .flatten()
}

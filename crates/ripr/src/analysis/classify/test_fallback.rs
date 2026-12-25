//! #21251: an assertion that expects the fallback the test itself wrote.
//!
//! `assert_eq!(parse("1").err().unwrap_or(E::Minus), E::Minus)` holds when
//! `parse("1")` is `Ok`, whatever error an added guard returns: the value
//! compared is then the test's own `E::Minus`. The assertion confirms no
//! change. A fallback that differs from the expected value keeps its credit,
//! because the comparison then fails as soon as the fallback is used.
//!
//! The reading is conservative: a call that really returns the expected value
//! loses its credit too, since the assertion alone cannot tell the two apart.
//! A changed condition is the exception. [`ChoiceOutcomes`] reads what each of
//! its sides returns, and a test keeps its credit when the compared value is
//! never the same on both.

mod choice;

use super::owner_value_sink::{macro_arguments, parse_expression};
use super::sealed_assertion::{initializer, plain_name};
use crate::analysis::extract::assertion_oracle_text;
use crate::analysis::rust_index::TestSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasArgList};
use ra_ap_syntax::{AstNode, SyntaxNode};

pub(in crate::analysis) use choice::ChoiceOutcomes;

/// Whether `assertion` compares a value read with a fallback to that same
/// fallback, and the changed condition behind `outcomes` could leave that
/// value alone.
pub(in crate::analysis) fn expects_the_tests_own_fallback(
    test: &TestSummary,
    assertion: &str,
    outcomes: Option<&ChoiceOutcomes>,
) -> bool {
    expects_fallback(&test.body, assertion, outcomes).unwrap_or(false)
}

fn expects_fallback(
    body: &str,
    assertion: &str,
    outcomes: Option<&ChoiceOutcomes>,
) -> Option<bool> {
    let ast::Expr::MacroExpr(call) = parse_expression(assertion_oracle_text(assertion)?.trim())?
    else {
        return None;
    };
    let call = call.macro_call()?;
    if call.path()?.segment()?.name_ref()?.text() != "assert_eq" {
        return None;
    }
    let operands = macro_arguments(&call)?;
    let [left, right, ..] = operands.as_slice() else {
        return None;
    };
    let parse = parse_clean_source_file_memoized(body)?;
    let body = parse.tree().syntax().clone();
    let left = settle(&body, parse_expression(left)?);
    let right = settle(&body, parse_expression(right)?);
    let falls_back = |value: &ast::Expr, expected: &ast::Expr| {
        fallback(value).is_some_and(|own| {
            code(&own) == code(expected)
                && !outcomes.is_some_and(|outcomes| outcomes.separates(value, &own))
        })
    };
    Some(falls_back(&left, &right) || falls_back(&right, &left))
}

/// The initializer behind a plain local, or the value itself.
fn settle(body: &SyntaxNode, value: ast::Expr) -> ast::Expr {
    let bound = match &value {
        ast::Expr::PathExpr(path) => plain_name(path).and_then(|name| initializer(body, &name)),
        _ => None,
    };
    bound.unwrap_or(value)
}

/// `D` in `value.unwrap_or(D)` or `value.unwrap_or_else(|..| D)`.
fn fallback(value: &ast::Expr) -> Option<ast::Expr> {
    let ast::Expr::MethodCallExpr(call) = value else {
        return None;
    };
    let mut arguments = call.arg_list()?.args();
    let (argument, None) = (arguments.next()?, arguments.next()) else {
        return None;
    };
    match (call.name_ref()?.text().trim(), argument) {
        ("unwrap_or", argument) => Some(argument),
        ("unwrap_or_else", ast::Expr::ClosureExpr(closure)) => closure.body(),
        _ => None,
    }
}

/// The tokens of `value` without the space and comments between them.
fn code(value: &ast::Expr) -> Vec<String> {
    value
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect()
}

#[cfg(test)]
mod tests;

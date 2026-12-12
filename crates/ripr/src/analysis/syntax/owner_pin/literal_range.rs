//! A `for` over a non-empty range of integer literals (#17829).
//!
//! `for base in 1..36 { .. }` runs its body at least once on every run, like
//! a `for` over a non-empty array (RIPR-SPEC-0197 rule 8): `a..b` and
//! `a..=b` on integer literals always build the core range types, whose
//! iteration no item in scope can change. Only execution is admitted. The
//! loop's names stay opaque to the expected-value check
//! (`opaque_row_names`), as ripr does not enumerate the values.

use ra_ap_syntax::ast::{self, HasAttrs, RangeItem};

/// Whether `table` iterates a range written as two integer literals that
/// holds at least one value: `a..b` with `a < b`, or `a..=b` with `a <= b`.
/// A bound may carry a leading `-`, a type suffix and one pair of
/// parentheses around the whole range. A missing bound, a name, a call, a
/// float or `char` bound, an attribute on the loop or the range, an empty
/// (`0..0`) or reversed (`5..3`) range and a range adapter
/// (`(0..n).rev()`) all answer false.
pub(super) fn iterates_non_empty_literal_range(table: &ast::ForExpr) -> bool {
    if table.attrs().next().is_some() {
        return false;
    }
    let Some(mut iterable) = table.iterable() else {
        return false;
    };
    if let ast::Expr::ParenExpr(inner) = &iterable {
        if inner.attrs().next().is_some() {
            return false;
        }
        let Some(inner) = inner.expr() else {
            return false;
        };
        iterable = inner;
    }
    let ast::Expr::RangeExpr(range) = iterable else {
        return false;
    };
    if range.attrs().next().is_some() {
        return false;
    }
    let (Some(start), Some(end), Some(op)) = (
        range.start().and_then(|bound| integer_literal(&bound)),
        range.end().and_then(|bound| integer_literal(&bound)),
        range.op_kind(),
    ) else {
        return false;
    };
    match op {
        ast::RangeOp::Exclusive => start < end,
        ast::RangeOp::Inclusive => start <= end,
    }
}

/// The value of an integer literal bound, optionally negated once.
fn integer_literal(bound: &ast::Expr) -> Option<i128> {
    let (negative, literal) = match bound {
        ast::Expr::Literal(literal) => (false, literal.clone()),
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Neg) => {
            match prefix.expr()? {
                ast::Expr::Literal(literal) => (true, literal),
                _ => return None,
            }
        }
        _ => return None,
    };
    if literal.attrs().next().is_some() {
        return None;
    }
    let ast::LiteralKind::IntNumber(number) = literal.kind() else {
        return None;
    };
    let value = i128::try_from(number.value().ok()?).ok()?;
    Some(if negative { -value } else { value })
}

#[cfg(test)]
mod tests;

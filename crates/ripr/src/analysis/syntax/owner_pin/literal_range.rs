//! A `for` over a non-empty range of integer literals (#17829).
//!
//! `for base in 1..36 { .. }` runs its body at least once on every run, like
//! a `for` over a non-empty array (RIPR-SPEC-0197 rule 8): `a..b` and
//! `a..=b` on integer literals always build the core range types, whose
//! iteration no item in scope can change. Only execution is admitted. The
//! loop's names stay opaque to the expected-value check
//! (`opaque_row_names`), as ripr does not enumerate the values.

use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasAttrs, HasLoopBody, HasName, RangeItem};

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

/// Every name bound by a `for` over a non-empty literal range in the test
/// text `body`, or by a pattern inside such a loop's body. ripr admits that
/// the loop runs but does not enumerate its values, so these names hold
/// values it has not read: a changed expression that spells one of them
/// (`ages` in `ages.iter()..`) is not observed through the test's own
/// `let ages = vec![40; n]` (#17829, RIPR-SPEC-0197). An unparsed body
/// binds nothing here.
pub(crate) fn names_bound_in_literal_range_loops(body: &str) -> Vec<String> {
    if !body.contains("for ") || !body.contains("..") {
        return Vec::new();
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(body) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for table in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::ForExpr::cast)
        .filter(iterates_non_empty_literal_range)
    {
        let bound = table
            .pat()
            .into_iter()
            .map(|pattern| pattern.syntax().clone())
            .chain(table.loop_body().map(|block| block.syntax().clone()))
            .flat_map(|node| node.descendants())
            .filter_map(ast::IdentPat::cast)
            .filter_map(|pattern| pattern.name());
        for name in bound {
            let name = name.text().to_string();
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

#[cfg(test)]
mod tests;

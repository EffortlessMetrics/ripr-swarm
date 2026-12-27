//! #19523: a cast of an integer literal whose value the target type keeps.
//!
//! `over(10u8 as u32)` passes the value `10`: widening or same-width casts of
//! a literal are exact, so the argument is as resolved as the literal itself.
//! A cast that wraps or truncates (`-1i64 as u32`, `300u16 as u8`) or one
//! ripr cannot read (a variable, a float, a chained cast) is not resolved.

use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, ast};

/// Whether `argument` is `<integer literal> as <integer type>` (the literal
/// optionally negated or parenthesized) and the literal's value fits the type.
pub(super) fn is_exact_literal_cast(argument: &str) -> bool {
    let wrapped = format!("fn ripr_literal_cast() {{ let _ = {argument}\n; }}");
    let Some(parse) = parse_clean_source_file_memoized(&wrapped) else {
        return false;
    };
    let Some(ast::Expr::CastExpr(cast)) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)
        .and_then(|binding| binding.initializer())
        .map(unparenthesized)
    else {
        return false;
    };
    let (Some(operand), Some(target)) = (cast.expr(), cast.ty()) else {
        return false;
    };
    let Some((negative, magnitude)) = integer_literal(operand) else {
        return false;
    };
    let target = target.syntax().text().to_string();
    let Some((signed, bits)) = integer_type(target.trim()) else {
        return false;
    };
    match (signed, negative) {
        (false, true) => magnitude == 0,
        (false, false) => bits >= 128 || magnitude < 1u128 << bits,
        (true, true) => magnitude <= 1u128 << (bits - 1),
        (true, false) => magnitude < 1u128 << (bits - 1),
    }
}

fn unparenthesized(mut expr: ast::Expr) -> ast::Expr {
    while let ast::Expr::ParenExpr(paren) = &expr {
        let Some(inner) = paren.expr() else {
            break;
        };
        expr = inner;
    }
    expr
}

/// An integer literal operand with its sign: `(is negated, magnitude)`.
fn integer_literal(expr: ast::Expr) -> Option<(bool, u128)> {
    match unparenthesized(expr) {
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Neg) => {
            let (negative, magnitude) = integer_literal(prefix.expr()?)?;
            (!negative).then_some((true, magnitude))
        }
        ast::Expr::Literal(literal) => {
            let text = literal.syntax().text().to_string().replace('_', "");
            let (radix, rest) = ["0x", "0b", "0o"]
                .iter()
                .zip([16, 2, 8])
                .find_map(|(prefix, radix)| text.strip_prefix(prefix).map(|rest| (radix, rest)))
                .unwrap_or((10, text.as_str()));
            // No digit of any radix is `u` or `i`, so a suffix starts there.
            let (digits, suffix) = rest.split_at(rest.find(['u', 'i']).unwrap_or(rest.len()));
            if !suffix.is_empty() && integer_type(suffix).is_none() {
                return None;
            }
            u128::from_str_radix(digits, radix)
                .ok()
                .map(|value| (false, value))
        }
        _ => None,
    }
}

/// `(signed, bit width)` of a primitive integer type name.
fn integer_type(name: &str) -> Option<(bool, u32)> {
    let (signed, width) = match name.strip_prefix('u') {
        Some(width) => (false, width),
        None => (true, name.strip_prefix('i')?),
    };
    match width {
        "8" => Some((signed, 8)),
        "16" => Some((signed, 16)),
        "32" => Some((signed, 32)),
        "64" => Some((signed, 64)),
        "128" => Some((signed, 128)),
        // The width of a pointer is not known statically.
        _ => None,
    }
}

#[cfg(test)]
mod tests;

//! #19523: an asserted operand that folds the owner's value to a constant.
//!
//! `assert_eq!(over(q) as u32 * 0, 0)` holds on every version of `over`: the
//! cast and the multiplication by a literal zero keep nothing of the call's
//! result. Such an assertion observes no boundary, so a boundary input in the
//! same test does not pair with it. Only provable collapses are read: a
//! literal `0` multiplier or `&` mask, a literal `1` remainder, and a boolean
//! `&& false` or `|| true`. Every other operand keeps its reading, so this can
//! only withhold credit, and only where the operand's value is the same
//! whatever the owner returns. A name the test binds to a plain owner call
//! (`let r = over(q);`) reads as that call. A zero spelled as a named
//! constant is not read.

use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, ast};

/// The names a test body binds directly to a call of `owner`
/// (`let r = over(q);`), so an operand folding `r` reads as folding the call.
pub(super) fn result_bindings(body: &str, owner: &str) -> Vec<String> {
    if !body.contains(owner) {
        return Vec::new();
    }
    let wrapped = format!("fn ripr_folded_body() {{ {body}\n}}");
    let Some(parse) = parse_clean_source_file(&wrapped) else {
        return Vec::new();
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .filter(|binding| binding.let_else().is_none())
        .filter_map(|binding| {
            let ast::Pat::IdentPat(name) = binding.pat()? else {
                return None;
            };
            let ast::Expr::CallExpr(call) = binding.initializer()? else {
                return None;
            };
            is_owner_call(&call, owner).then(|| name.name().map(|name| name.text().to_string()))?
        })
        .collect()
}

/// Whether some owner call named `owner` in `operand` (or a name in `bound`
/// that holds one) reaches the operand's value only through a step that
/// discards it.
pub(super) fn collapses_owner_call(operand: &str, owner: &str, bound: &[String]) -> bool {
    if !operand.contains(owner) && !bound.iter().any(|name| operand.contains(name.as_str())) {
        return false;
    }
    let wrapped = format!("fn ripr_folded_operand() {{ let _ = {operand}\n; }}");
    let Some(parse) = parse_clean_source_file(&wrapped) else {
        return false;
    };
    let Some(root) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)
        .and_then(|binding| binding.initializer())
    else {
        return false;
    };
    let calls = root
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|call| is_owner_call(call, owner))
        .map(|call| call.syntax().clone());
    let names = root
        .syntax()
        .descendants()
        .filter_map(ast::PathExpr::cast)
        .filter(|path| {
            path.path().is_some_and(|path| {
                path.qualifier().is_none()
                    && path
                        .segment()
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|name| bound.iter().any(|bound| bound == name.text()))
            })
        })
        .map(|path| path.syntax().clone());
    calls.chain(names).any(|site| {
        let mut child = site;
        while child != *root.syntax() {
            let Some(parent) = child.parent() else {
                return false;
            };
            if let Some(binary) = ast::BinExpr::cast(parent.clone())
                && step_discards(&binary, &child)
            {
                return true;
            }
            child = parent;
        }
        false
    })
}

fn is_owner_call(call: &ast::CallExpr, owner: &str) -> bool {
    matches!(call.expr(), Some(ast::Expr::PathExpr(path)) if path.path().is_some_and(|path| {
        path.qualifier().is_none()
            && path.segment().and_then(|segment| segment.name_ref()).is_some_and(|name| name.text() == owner)
    }))
}

/// Whether `binary`, with the owner-bearing operand `child`, has the same
/// value for every value of that operand.
fn step_discards(binary: &ast::BinExpr, child: &ra_ap_syntax::SyntaxNode) -> bool {
    use ast::BinaryOp::{ArithOp, LogicOp};
    let Some(op) = binary.op_kind() else {
        return false;
    };
    let (Some(lhs), Some(rhs)) = (binary.lhs(), binary.rhs()) else {
        return false;
    };
    let other = if lhs.syntax() == child { rhs } else { lhs };
    let literal = literal_text(&other);
    match op {
        ArithOp(ast::ArithOp::Mul | ast::ArithOp::BitAnd) => literal.as_deref() == Some("0"),
        // `x % 1` is 0 only with the call on the left.
        ArithOp(ast::ArithOp::Rem) => {
            binary.lhs().is_some_and(|lhs| lhs.syntax() == child) && literal.as_deref() == Some("1")
        }
        LogicOp(ast::LogicOp::And) => literal.as_deref() == Some("false"),
        LogicOp(ast::LogicOp::Or) => literal.as_deref() == Some("true"),
        _ => false,
    }
}

/// The value of a literal operand as a normal spelling (`0u32`, `0_u32`,
/// `0x0`, `0b0`, `0o0` and `0.0` all read `0`; `0x1` and `1.0` read `1`), or
/// `None` for any other expression. A float other than zero and one reads
/// as `float`, which no step treats as a discarding operand.
fn literal_text(expr: &ast::Expr) -> Option<String> {
    const INTEGER_SUFFIXES: [&str; 12] = [
        "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
    ];
    let mut expr = expr.clone();
    while let ast::Expr::ParenExpr(paren) = &expr {
        expr = paren.expr()?;
    }
    let ast::Expr::Literal(literal) = expr else {
        return None;
    };
    let text = literal.syntax().text().to_string();
    if text == "true" || text == "false" {
        return Some(text);
    }
    let text = text.replace('_', "");
    for (prefix, radix) in [("0x", 16), ("0b", 2), ("0o", 8)] {
        if let Some(rest) = text.strip_prefix(prefix) {
            // No radix digit is `u` or `i`, so the suffix starts there.
            let (digits, suffix) = rest.split_at(rest.find(['u', 'i']).unwrap_or(rest.len()));
            if !suffix.is_empty() && !INTEGER_SUFFIXES.contains(&suffix) {
                return None;
            }
            return u128::from_str_radix(digits, radix)
                .ok()
                .map(|value| value.to_string());
        }
    }
    let (number, float_suffix) = match text.strip_suffix("f32").or(text.strip_suffix("f64")) {
        Some(number) => (number, true),
        None => (text.as_str(), false),
    };
    if float_suffix || number.contains(['.', 'e', 'E']) {
        return number.parse::<f64>().ok().map(|value| {
            if value == 0.0 {
                "0".to_string()
            } else if (value - 1.0).abs() < f64::EPSILON {
                "1".to_string()
            } else {
                "float".to_string()
            }
        });
    }
    let end = text
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(text.len());
    let (digits, suffix) = text.split_at(end);
    (!digits.is_empty() && (suffix.is_empty() || INTEGER_SUFFIXES.contains(&suffix))).then(|| {
        let trimmed = digits.trim_start_matches('0');
        if trimmed.is_empty() { "0" } else { trimmed }.to_string()
    })
}

#[cfg(test)]
mod tests;

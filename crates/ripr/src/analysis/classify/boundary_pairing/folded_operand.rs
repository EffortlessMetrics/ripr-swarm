//! #19523: an asserted operand that folds the owner's value to a constant.
//!
//! `assert_eq!(over(q) as u32 * 0, 0)` holds on every version of `over`: the
//! cast and the multiplication by a literal zero keep nothing of the call's
//! result. Such an assertion observes no boundary, so a boundary input in the
//! same test does not pair with it. Only provable collapses are read: a
//! literal `0` multiplier or `&` mask, a literal `1` remainder, and a boolean
//! `&& false` or `|| true`. Every other operand keeps its reading, so this can
//! only withhold credit, and only where the operand's value is the same
//! whatever the owner returns.

use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, ast};

/// Whether some owner call named `owner` in `operand` reaches the operand's
/// value only through a step that discards it.
pub(super) fn collapses_owner_call(operand: &str, owner: &str) -> bool {
    if !operand.contains(owner) {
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
    root.syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|call| is_owner_call(call, owner))
        .any(|call| {
            let mut child = call.syntax().clone();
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

/// The text of a literal operand without its integer suffix and digit
/// separators (`0u32` reads `0`), or `None` for any other expression.
fn literal_text(expr: &ast::Expr) -> Option<String> {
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
    let digits: String = text
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '_')
        .filter(|ch| *ch != '_')
        .collect();
    let rest = &text[text
        .find(|ch: char| !(ch.is_ascii_digit() || ch == '_'))
        .unwrap_or(text.len())..];
    let suffix_ok = rest.is_empty()
        || [
            "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
        ]
        .contains(&rest);
    (suffix_ok && !digits.is_empty())
        .then(|| digits.trim_start_matches('0').to_string())
        .map(|trimmed| {
            if trimmed.is_empty() {
                "0".to_string()
            } else {
                trimmed
            }
        })
}

#[cfg(test)]
mod tests {
    use super::collapses_owner_call;

    #[test]
    fn a_literal_zero_multiplier_or_mask_discards_the_call() {
        assert!(collapses_owner_call("over(q) as u32 * 0", "over"));
        assert!(collapses_owner_call("0u32 * (over(q) as u32)", "over"));
        assert!(collapses_owner_call("(over(q) as u8) & 0", "over"));
        assert!(collapses_owner_call("over(q) as u32 % 1", "over"));
        assert!(collapses_owner_call("over(q) && false", "over"));
        assert!(collapses_owner_call("over(q) || true", "over"));
        assert!(collapses_owner_call("over(q) as u32 * 0 == 0", "over"));
    }

    #[test]
    fn a_step_that_keeps_the_value_does_not_collapse() {
        assert!(!collapses_owner_call("over(q)", "over"));
        assert!(!collapses_owner_call("over(q) as u32 * 1", "over"));
        assert!(!collapses_owner_call("over(q) as u32 + 0", "over"));
        assert!(!collapses_owner_call("over(q) as u32 * 2", "over"));
        assert!(!collapses_owner_call("1 % (over(q) as u32 + 1)", "over"));
        assert!(!collapses_owner_call("over(q) && true", "over"));
        assert!(!collapses_owner_call("!over(q)", "over"));
        assert!(!collapses_owner_call("other(q) as u32 * 0", "over"));
        assert!(!collapses_owner_call("over(q) as u32 * Z", "over"));
    }
}

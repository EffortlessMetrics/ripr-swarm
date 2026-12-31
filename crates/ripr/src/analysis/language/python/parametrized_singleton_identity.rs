//! Quote-aware ` is ` → ` == ` rewrite on credited parametrized identity gates (#21865).
//!
//! Parametrize identity credit lives in `bool_oracle::settle_parametrized_names`.

use super::approx_band::parse_expression;
use rustpython_parser::ast::{self, Expr};

/// Row/table readers only match `==` today; gates read the equivalent form
/// (`bool_oracle::pin_parametrized_bool_identity`, #21865).
pub(super) fn singleton_identity_equality_gate(gate_text: &str) -> Option<String> {
    let expr = gate_text.strip_prefix("assert ")?.trim();
    if expr.contains(" is not ") {
        return None;
    }
    let Expr::Compare(compare) = parse_expression(expr)? else {
        return None;
    };
    let ([ast::CmpOp::Is], [_]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
        return None;
    };
    let rewritten = replace_top_level_is_with_eq(expr)?;
    Some(format!("assert {rewritten}"))
}

/// Replace the first top-level ` is ` operator, ignoring ` is ` inside literals.
fn replace_top_level_is_with_eq(expr: &str) -> Option<String> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut depth = 0usize;
    let mut is_at: Option<usize> = None;
    for (index, character) in expr.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == open {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ' ' if depth == 0 && expr[index..].starts_with(" is ") => {
                is_at = Some(index);
                break;
            }
            _ => {}
        }
    }
    let at = is_at?;
    Some(format!("{} == {}", &expr[..at], &expr[at + " is ".len()..]))
}

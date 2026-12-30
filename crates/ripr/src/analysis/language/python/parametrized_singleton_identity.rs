//! `assert f(x) is expect` when every parametrize row supplies `True`, `False`,
//! or `None` (#21865).
//!
//! A literal `is True` / `is False` / `is None` already grades exact during
//! extraction. A direct pytest parametrize argname whose recorded rows are all
//! one of those singletons pins the same value once the body does not rebind it.

use super::approx_band::parse_expression;
use super::parametrize::PythonParametrizeCases;
use super::sink_alignment::binds_by_walrus;
use super::{PythonAssertion, PythonOracleShape};
use crate::domain::{OracleKind, OracleStrength};
use rustpython_parser::ast::{self, Expr, Stmt};

/// Re-read weak `is <param>` identity assertions against settled parametrize rows.
pub(super) fn credit_parametrized_singleton_identity(
    assertions: &mut [PythonAssertion],
    body: &[Stmt],
    function_text: &str,
    cases: Option<&PythonParametrizeCases>,
    takes_value: impl Fn(&str) -> bool,
) {
    let Some(unbound) = cases.and_then(|cases| cases.clone().excluding_body_bindings(body)) else {
        return;
    };
    if unbound.cases.is_empty() {
        return;
    }
    for assertion in assertions {
        if assertion.oracle_strength == OracleStrength::Strong {
            continue;
        }
        if assertion.oracle_kind != OracleKind::RelationalCheck {
            continue;
        }
        let Some(param) = parametrized_singleton_param(
            &assertion.gate_text,
            &unbound,
            &takes_value,
            function_text,
        ) else {
            continue;
        };
        if !unbound.cases.iter().all(|case| {
            case.get(param.as_str())
                .is_some_and(|value| is_singleton_argvalue_text(value))
        }) {
            continue;
        }
        if let Some(gate) = singleton_identity_equality_gate(&assertion.gate_text) {
            assertion.gate_text = gate;
        }
        assertion.oracle_kind = OracleKind::ExactValue;
        assertion.oracle_strength = OracleStrength::Strong;
        assertion.oracle_shape = PythonOracleShape::ExactAssertion;
    }
}

/// Row/table readers only match `==` today; gates read the equivalent form
/// (`bool_oracle::credit`, #21865).
fn singleton_identity_equality_gate(gate_text: &str) -> Option<String> {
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

fn parametrized_singleton_param(
    gate_text: &str,
    cases: &PythonParametrizeCases,
    takes_value: &impl Fn(&str) -> bool,
    function_text: &str,
) -> Option<String> {
    let expr_text = gate_text.strip_prefix("assert ")?.trim();
    let Expr::Compare(compare) = parse_expression(expr_text)? else {
        return None;
    };
    let ([ast::CmpOp::Is], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return None;
    };
    let left = compare.left.as_ref();
    let left_param = param_name(left)
        .filter(|name| settled_parametrize_name(name, cases, takes_value, function_text));
    let right_param = param_name(right)
        .filter(|name| settled_parametrize_name(name, cases, takes_value, function_text));
    match (left_param, right_param) {
        (Some(left), Some(right)) if left == right => None,
        (Some(_), Some(_)) => None,
        (Some(param), None) if !is_singleton_literal_expr(right) && param_name(right).is_none() => {
            Some(param.to_string())
        }
        (None, Some(param)) if !is_singleton_literal_expr(left) && param_name(left).is_none() => {
            Some(param.to_string())
        }
        _ => None,
    }
}

fn param_name(expr: &Expr) -> Option<&str> {
    let Expr::Name(name) = expr else {
        return None;
    };
    Some(name.id.as_str())
}

fn settled_parametrize_name(
    name: &str,
    cases: &PythonParametrizeCases,
    takes_value: &impl Fn(&str) -> bool,
    function_text: &str,
) -> bool {
    cases.binds(name)
        && takes_value(name)
        && !binds_by_walrus(function_text, name)
        && !function_text.contains(":=")
}

fn is_singleton_literal_expr(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Bool(_) | ast::Constant::None,
            ..
        })
    )
}

/// Source text of one argvalue, as stored by `parametrize.rs`.
fn is_singleton_argvalue_text(text: &str) -> bool {
    matches!(text.trim(), "True" | "False" | "None")
}

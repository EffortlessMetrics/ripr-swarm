//! A one-line edit whose only change is a numeric literal inside an
//! arithmetic expression over the owner's parameters (#16973).
//!
//! `return round(days / 30.5)` to `return round(days / 30.4)` gives a
//! different result only for a `days` the two divisors round differently:
//! `137` is one, `31` and `61` are not. A strong exact-value assertion whose
//! every call passes a value both versions map to the same result passes
//! before and after the edit, so reach plus a strong oracle does not
//! discriminate it.
//!
//! The rule reads one line shape: `return <expr>` or `<name> = <expr>`,
//! where the old and new lines lex to the same tokens except one or more
//! `int` or `float` literals, and `<expr>` uses only literals, owner
//! parameters the body never rebinds, arithmetic, comparisons, conditional
//! expressions and the unshadowed builtin `round` with one argument. Each
//! strong related call (`boundary.rs`) must bind every parameter the
//! expression names to a literal; both versions are evaluated with the
//! module-value evaluator (`module_value.rs`), and every call must give the
//! same value of the same type, a float bit for bit. Anything the evaluator
//! does not model, a raise included, leaves the verdict to the other rules.
//!
//! An assignment is read as well as a `return`: the parameters are stable,
//! so the assigned name holds the same value under both versions wherever
//! the line runs, and everything after it computes the same.

use super::PythonOwner;
use super::arm_activation::builtin_names_intact;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::strong_owner_call_values;
use super::call_variant::{PythonCallVariantEvidence, spellings};
use super::module_value::{Scope, Value, evaluate};
use super::related_tests::PythonRelatedCandidate;
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use rustpython_parser::{Mode, Tok, parse};

/// The largest non-negative integer the discriminator search tries.
const EXAMPLE_SEARCH_LIMIT: i128 = 10_000;

/// Evidence that every strong related call binds the changed expression's
/// parameters to values both versions evaluate alike, or None.
pub(super) fn python_constant_arithmetic_evidence(
    old_line: &str,
    new_line: &str,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonCallVariantEvidence> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
    ) || owner.term_facts.calls_own_name()
    {
        // A recursive call can pass the expression a value no test call
        // spells.
        return None;
    }
    let (old_expr, new_expr, old_text, new_text) = changed_expression(old_line, new_line)?;
    let mut params = Vec::new();
    if !readable(&old_expr, &mut params) || !readable(&new_expr, &mut params) {
        return None;
    }
    params.sort();
    params.dedup();
    if params.is_empty() {
        // A literal-only expression differs on every input.
        return None;
    }
    for param in &params {
        if !owner
            .parameters
            .iter()
            .any(|parameter| &parameter.name == param)
            || !owner.term_facts.is_stable_parameter(param)
        {
            return None;
        }
    }
    if calls_round(&old_expr) || calls_round(&new_expr) {
        // A bare `round` is the builtin only when nothing in the owner's
        // file rebinds the name.
        if !owner_source.is_some_and(|source| builtin_names_intact(owner, source, &["round"])) {
            return None;
        }
    }
    let rows = strong_owner_call_values(owner, related_candidates, focus)?;
    if rows.is_empty() {
        return None;
    }
    for row in &rows {
        let bindings: Vec<(String, Value)> = params
            .iter()
            .map(|param| Some((param.clone(), literal(row.values.get(param)?)?)))
            .collect::<Option<_>>()?;
        if !same_value(&run(&old_expr, &bindings)?, &run(&new_expr, &bindings)?) {
            return None;
        }
    }
    let example = match params.as_slice() {
        [param] => first_difference(&old_expr, &new_expr, param),
        _ => None,
    };
    let names = params
        .iter()
        .map(|param| format!("`{param}`"))
        .collect::<Vec<_>>()
        .join(" and ");
    Some(PythonCallVariantEvidence {
        discriminator: format!(
            "{names} with a value that `{old_text}` and `{new_text}` evaluate differently{}",
            match example {
                Some(example) => format!(", such as `{example}`"),
                None => String::new(),
            }
        ),
        old_call: old_text,
        new_call: new_text,
    })
}

/// The old and new expression of a `return <expr>` or `<name> = <expr>`
/// line pair whose only differing tokens are numeric literals, with their
/// source spellings.
fn changed_expression(old_line: &str, new_line: &str) -> Option<(Expr, Expr, String, String)> {
    // A line that also changes its block changes which code runs around it.
    let indent = |line: &str| line.len() - line.trim_start().len();
    if old_line.get(..indent(old_line)) != new_line.get(..indent(new_line)) {
        return None;
    }
    let old_tokens = spellings(old_line)?;
    let new_tokens = spellings(new_line)?;
    if old_tokens.len() != new_tokens.len() {
        return None;
    }
    let numeric = |tok: &Tok| matches!(tok, Tok::Int { .. } | Tok::Float { .. });
    let mut changed = false;
    for ((old_tok, old_text), (new_tok, new_text)) in old_tokens.iter().zip(&new_tokens) {
        if old_tok == new_tok && old_text == new_text {
            continue;
        }
        if !numeric(old_tok) || !numeric(new_tok) {
            return None;
        }
        changed = true;
    }
    if !changed {
        return None;
    }
    let (old_target, old_expr, old_text) = statement_expression(old_line)?;
    let (new_target, new_expr, new_text) = statement_expression(new_line)?;
    (old_target == new_target).then_some((old_expr, new_expr, old_text, new_text))
}

/// The assigned name (or None for a `return`), the expression and its
/// spelling of a one-statement line.
fn statement_expression(line: &str) -> Option<(Option<String>, Expr, String)> {
    let text = line.trim();
    let Mod::Module(module) = parse(text, Mode::Module, "<changed line>").ok()? else {
        return None;
    };
    let [statement] = module.body.as_slice() else {
        return None;
    };
    let (target, value) = match statement {
        Stmt::Return(ret) => (None, ret.value.as_deref()?),
        Stmt::Assign(assign) => {
            let [Expr::Name(name)] = assign.targets.as_slice() else {
                return None;
            };
            (Some(name.id.to_string()), assign.value.as_ref())
        }
        _ => return None,
    };
    let spelled = super::source_utils::text_for_range(text, ast::Ranged::range(value));
    Some((target, value.clone(), spelled))
}

/// Whether the evaluator models every node of the expression, collecting the
/// names it reads. Calls other than one-argument `round` are refused here, so
/// the evaluator's model, receiver and forwarder paths never apply.
fn readable(expr: &Expr, names: &mut Vec<String>) -> bool {
    match expr {
        Expr::Constant(constant) => matches!(
            constant.value,
            ast::Constant::Int(_) | ast::Constant::Float(_) | ast::Constant::Bool(_)
        ),
        Expr::Name(name) => {
            names.push(name.id.to_string());
            true
        }
        Expr::UnaryOp(unary) => {
            !matches!(unary.op, ast::UnaryOp::Invert) && readable(&unary.operand, names)
        }
        Expr::BinOp(binary) => readable(&binary.left, names) && readable(&binary.right, names),
        Expr::BoolOp(bool_op) => bool_op.values.iter().all(|value| readable(value, names)),
        Expr::IfExp(conditional) => {
            readable(&conditional.test, names)
                && readable(&conditional.body, names)
                && readable(&conditional.orelse, names)
        }
        Expr::Compare(compare) => {
            readable(&compare.left, names)
                && compare
                    .comparators
                    .iter()
                    .all(|comparator| readable(comparator, names))
        }
        Expr::Call(call) => {
            matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "round")
                && call.keywords.is_empty()
                && matches!(call.args.as_slice(), [argument] if readable(argument, names))
        }
        _ => false,
    }
}

fn calls_round(expr: &Expr) -> bool {
    match expr {
        Expr::Call(_) => true,
        Expr::UnaryOp(unary) => calls_round(&unary.operand),
        Expr::BinOp(binary) => calls_round(&binary.left) || calls_round(&binary.right),
        Expr::BoolOp(bool_op) => bool_op.values.iter().any(calls_round),
        Expr::IfExp(conditional) => {
            calls_round(&conditional.test)
                || calls_round(&conditional.body)
                || calls_round(&conditional.orelse)
        }
        Expr::Compare(compare) => {
            calls_round(&compare.left) || compare.comparators.iter().any(calls_round)
        }
        _ => false,
    }
}

/// The expression's value with the parameters bound; None when the evaluator
/// cannot decide it.
fn run(expr: &Expr, bindings: &[(String, Value)]) -> Option<Value> {
    evaluate(
        expr,
        &Scope {
            constant: "",
            value: &Value::Int(0),
            parameters: Some(bindings),
            constant_spellings: &[],
            reader_spellings: &[],
            reader: None,
            model: None,
            receiver: None,
            floats: true,
            callee: None,
        },
    )
}

/// A call's literal argument as a value: a number, a bool or a string, with
/// a sign; None for anything else.
fn literal(text: &str) -> Option<Value> {
    let Mod::Expression(expression) = parse(text.trim(), Mode::Expression, "<argument>").ok()?
    else {
        return None;
    };
    let body = expression.body.as_ref();
    let operand = match body {
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd) => {
            unary.operand.as_ref()
        }
        other => other,
    };
    if !matches!(
        operand,
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Int(_)
                | ast::Constant::Float(_)
                | ast::Constant::Bool(_)
                | ast::Constant::Str(_),
            ..
        })
    ) {
        return None;
    }
    run(body, &[])
}

/// Python would print and compare the two results alike: the same type and
/// value, a float bit for bit (`0.0` and `-0.0` differ under `repr`).
fn same_value(old: &Value, new: &Value) -> bool {
    match (old, new) {
        (Value::Float(old), Value::Float(new)) => old.to_bits() == new.to_bits(),
        (Value::Int(old), Value::Int(new)) => old == new,
        (Value::Bool(old), Value::Bool(new)) => old == new,
        (Value::Str(old), Value::Str(new)) => old == new,
        _ => false,
    }
}

/// The first non-negative integer the two versions evaluate differently,
/// within a bounded search.
fn first_difference(old: &Expr, new: &Expr, param: &str) -> Option<i128> {
    (0..=EXAMPLE_SEARCH_LIMIT).find(|&candidate| {
        let bindings = [(param.to_string(), Value::Int(candidate))];
        match (run(old, &bindings), run(new, &bindings)) {
            (Some(old), Some(new)) => !same_value(&old, &new),
            _ => false,
        }
    })
}

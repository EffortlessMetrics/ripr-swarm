//! Live prefix of an exception assertion's `with` body (#17971, #22171).
//!
//! Python leaves the block on the first raised exception, so statements after
//! the first that can raise never run. Assertion collection already truncates
//! the body there; owner-call and changed-token credit must use the same
//! prefix.

use super::expr_full_name;
use super::message_pin::argument_raise::exception_body_statements_from_gate;
use super::module_constants::visit_exprs_in_statements;
use super::oracles::constant_truth;
use super::related_tests::{exception_body, exception_body_defers};
use rustpython_parser::ast::{self, Constant, Expr, Stmt, UnaryOp};
use std::collections::HashMap;

pub(super) use super::message_pin::owner_run::OwnerRunRaisesTerminator;

fn is_unittest_raises_receiver(full_name: &str) -> bool {
    full_name.ends_with(".assertRaises") || full_name.ends_with(".assertRaisesRegex")
}

/// Whether every `with` item is an exception context manager, so the body's
/// live prefix matches #17971 (#22171 dead-code marking). A header that also
/// lists another item (`with pytest.raises(E), open(path):`) is not truncated
/// here, matching the fail-closed constructor-credit rule (#20167).
pub(super) fn raises_with_truncating_body(items: &[ast::WithItem]) -> bool {
    !items.is_empty()
        && items.iter().all(|item| {
            let Expr::Call(call) = &item.context_expr else {
                return false;
            };
            let Some(name) = expr_full_name(call.func.as_ref()) else {
                return false;
            };
            (name == "pytest.raises" || name == "raises" || is_unittest_raises_receiver(&name))
                && call
                    .args
                    .first()
                    .or_else(|| {
                        call.keywords.iter().find_map(|keyword| {
                            (keyword.arg.as_deref() == Some("expected_exception"))
                                .then_some(&keyword.value)
                        })
                    })
                    .is_some()
                && !call
                    .args
                    .iter()
                    .chain(call.keywords.iter().map(|keyword| &keyword.value))
                    .any(|argument| matches!(argument, Expr::Starred(_)))
        })
}

/// A statement that cannot raise: `pass`, or binding a literal to plain names.
/// A subscript or attribute target (`d[5] = 1`) and a name value (`x = y`) can
/// raise, so neither counts.
pub(super) fn statement_cannot_raise(stmt: &Stmt) -> bool {
    fn literal(value: &Expr) -> bool {
        fn numeric_constant(expr: &Expr) -> bool {
            matches!(
                expr,
                Expr::Constant(ast::ExprConstant { value, .. }) if matches!(
                    value,
                    Constant::Int(_) | Constant::Float(_) | Constant::Complex { .. }
                )
            )
        }
        match value {
            Expr::Constant(_) => true,
            Expr::UnaryOp(unary) => {
                matches!(unary.op, UnaryOp::USub | UnaryOp::UAdd)
                    && numeric_constant(unary.operand.as_ref())
            }
            _ => false,
        }
    }
    match stmt {
        Stmt::Pass(_) => true,
        Stmt::Assign(assign) => {
            assign
                .targets
                .iter()
                .all(|target| matches!(target, Expr::Name(_)))
                && literal(assign.value.as_ref())
        }
        Stmt::AnnAssign(assign) => {
            matches!(assign.target.as_ref(), Expr::Name(_))
                && assign.value.as_deref().is_some_and(literal)
        }
        _ => false,
    }
}

/// A statement whose body runs further statements. When one of these is the
/// first that can raise, which of its nested statements run before the raise
/// is unknown, so nothing inside it is credited as reachable.
pub(super) fn statement_is_compound(stmt: &Stmt) -> bool {
    matches!(
        stmt,
        Stmt::If(_)
            | Stmt::For(_)
            | Stmt::AsyncFor(_)
            | Stmt::While(_)
            | Stmt::Try(_)
            | Stmt::TryStar(_)
            | Stmt::With(_)
            | Stmt::AsyncWith(_)
            | Stmt::Match(_)
            | Stmt::FunctionDef(_)
            | Stmt::AsyncFunctionDef(_)
            | Stmt::ClassDef(_)
    )
}

enum LivePrefixMode {
    /// `collect_with_body_assertions`: fail closed on compound raise sites.
    Assertions,
    /// Dead-code ranges and token reachability: truncate after the first
    /// statement that can raise inside a raises body.
    RaisesDeadCode,
    /// Owner-call credit: truncate only at a **known** raise (#22171 review).
    RaisesCredit,
}

/// Statements collected as assertions inside a truncating `pytest.raises` body.
pub(super) fn live_body_prefix_for_assertions(body: &[Stmt]) -> &[Stmt] {
    live_body_prefix_with_mode(body, LivePrefixMode::Assertions, None)
}

/// Statements that can run before the first raising statement for dead-code
/// marking and changed-token reachability inside a raises body.
pub(super) fn live_body_prefix(body: &[Stmt]) -> &[Stmt] {
    live_body_prefix_with_mode(body, LivePrefixMode::RaisesDeadCode, None)
}

/// Like [`live_body_prefix`], plus owner [`OwnerRunRaisesTerminator`] when
/// available (#22171 review).
pub(super) fn live_body_prefix_for_credit<'a>(
    body: &'a [Stmt],
    terminator: Option<&OwnerRunRaisesTerminator>,
) -> &'a [Stmt] {
    live_body_prefix_with_mode(body, LivePrefixMode::RaisesCredit, terminator)
}

fn live_body_prefix_with_mode<'a>(
    body: &'a [Stmt],
    mode: LivePrefixMode,
    credit_terminator: Option<&OwnerRunRaisesTerminator>,
) -> &'a [Stmt] {
    for (at, stmt) in body.iter().enumerate() {
        if statement_cannot_raise(stmt) {
            continue;
        }
        if literal_false_inert_if(stmt) {
            continue;
        }
        if let Some(if_body) = literal_true_if_body(stmt) {
            if body_cannot_raise(if_body) {
                continue;
            }
            return match mode {
                LivePrefixMode::Assertions => &body[..at],
                LivePrefixMode::RaisesDeadCode | LivePrefixMode::RaisesCredit => &body[..=at],
            };
        }
        if matches!(mode, LivePrefixMode::RaisesCredit)
            && (matches!(stmt, Stmt::Raise(_))
                || credit_terminator.is_some_and(|t| t.terminates(stmt)))
        {
            return &body[..=at];
        }
        if statement_is_compound(stmt) {
            return match mode {
                LivePrefixMode::Assertions => &body[..at],
                LivePrefixMode::RaisesDeadCode | LivePrefixMode::RaisesCredit => {
                    if let Stmt::If(if_stmt) = stmt
                        && constant_truth(&if_stmt.test).is_none()
                    {
                        continue;
                    }
                    if compound_body_always_runs(stmt) {
                        &body[..=at]
                    } else {
                        &body[..at]
                    }
                }
            };
        }
        if matches!(mode, LivePrefixMode::RaisesCredit) {
            continue;
        }
        return &body[..=at];
    }
    body
}

/// Compounds whose body or try suite always starts on entry to the raises block.
fn compound_body_always_runs(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::If(if_stmt) => constant_truth(&if_stmt.test) == Some(true),
        Stmt::While(while_stmt) => constant_truth(&while_stmt.test) != Some(false),
        Stmt::For(_)
        | Stmt::AsyncFor(_)
        | Stmt::Try(_)
        | Stmt::TryStar(_)
        | Stmt::With(_)
        | Stmt::AsyncWith(_) => true,
        _ => false,
    }
}

fn literal_true_if_body(stmt: &Stmt) -> Option<&[Stmt]> {
    if let Stmt::If(if_stmt) = stmt
        && constant_truth(&if_stmt.test) == Some(true)
    {
        return Some(&if_stmt.body);
    }
    None
}

/// An `if False:` (or other falsy literal) whose taken branch cannot raise and
/// whose `else` arm is empty or inert, so execution continues with the rest of
/// the raises body.
fn literal_false_inert_if(stmt: &Stmt) -> bool {
    let Stmt::If(if_stmt) = stmt else {
        return false;
    };
    constant_truth(&if_stmt.test) == Some(false)
        && body_cannot_raise(&if_stmt.body)
        && (if_stmt.orelse.is_empty() || if_stmt.orelse.iter().all(statement_cannot_raise))
}

/// Whether every statement in `body` is known not to raise, including through
/// literal-true `if` suites that always execute.
fn body_cannot_raise(body: &[Stmt]) -> bool {
    body.iter().all(|stmt| {
        statement_cannot_raise(stmt) || literal_true_if_body(stmt).is_some_and(body_cannot_raise)
    })
}

/// Whether a call to `callee` appears in the live prefix of an exception
/// assertion's body, with optional same-module helper expansion (#22171).
pub(super) fn exception_body_calls_reachable_with_helpers(
    gate_text: &str,
    item_text: &str,
    body_end: Option<usize>,
    callee: &str,
    helper_callees: Option<&HashMap<String, Vec<String>>>,
    credit_terminator: Option<&OwnerRunRaisesTerminator>,
) -> Option<bool> {
    let body_text = exception_body(gate_text, item_text, body_end)?;
    if exception_body_defers(body_text) {
        return Some(false);
    }
    let body = exception_body_statements_from_gate(gate_text, item_text, body_end, false)?;
    let prefix = live_body_prefix_for_credit(&body, credit_terminator);
    Some(
        calls_callee_in_statements(prefix, callee)
            || helper_callees.is_some_and(|map| calls_callee_through_helpers(prefix, callee, map)),
    )
}

/// Whether `token` appears as a whole identifier in the live prefix.
/// `None` when the body cannot be read.
pub(super) fn exception_body_observes_token_reachable(
    gate_text: &str,
    item_text: &str,
    body_end: Option<usize>,
    token: &str,
) -> Option<bool> {
    if token.is_empty() {
        return Some(false);
    }
    let body_text = exception_body(gate_text, item_text, body_end)?;
    if exception_body_defers(body_text) {
        return Some(false);
    }
    let body = exception_body_statements_from_gate(gate_text, item_text, body_end, false)?;
    Some(observes_token_in_statements(live_body_prefix(&body), token))
}

fn calls_callee_through_helpers(
    statements: &[Stmt],
    callee: &str,
    helper_callees: &HashMap<String, Vec<String>>,
) -> bool {
    let mut found = false;
    walk_live_statements(statements, &mut |stmts| {
        visit_exprs_in_statements(stmts, &mut |expr| {
            let Expr::Call(call) = expr else {
                return;
            };
            let Some(helper_key) = helper_lookup_key(call.func.as_ref()) else {
                return;
            };
            if helper_callees
                .get(&helper_key)
                .is_some_and(|callees| callees.iter().any(|c| c == callee))
            {
                found = true;
            }
        });
    });
    found
}

fn calls_callee_in_statements(statements: &[Stmt], callee: &str) -> bool {
    let mut found = false;
    walk_live_statements(statements, &mut |stmts| {
        visit_exprs_in_statements(stmts, &mut |expr| {
            let Expr::Call(call) = expr else {
                return;
            };
            if call_matches_callee(call, callee) {
                found = true;
            }
        });
    });
    found
}

fn call_matches_callee(call: &ast::ExprCall, callee: &str) -> bool {
    if expr_full_name(call.func.as_ref()).as_deref() == Some(callee) {
        return true;
    }
    matches!(
        call.func.as_ref(),
        Expr::Name(name) if name.id.as_str() == callee
    )
}

fn helper_lookup_key(func: &Expr) -> Option<String> {
    match func {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => match attribute.value.as_ref() {
            Expr::Name(self_name) if self_name.id.as_str() == "self" => {
                Some(format!("self.{}", attribute.attr))
            }
            _ => None,
        },
        _ => None,
    }
}

fn observes_token_in_statements(statements: &[Stmt], token: &str) -> bool {
    let mut found = false;
    walk_live_statements(statements, &mut |stmts| {
        visit_exprs_in_statements(stmts, &mut |expr| {
            if observes_token_in_expr(expr, token) {
                found = true;
            }
        });
    });
    found
}

/// Visit statement groups in the live prefix, recursing into a literal-true `if`
/// body the way dead-code marking does.
fn walk_live_statements(statements: &[Stmt], visit: &mut impl FnMut(&[Stmt])) {
    let prefix = live_body_prefix(statements);
    for stmt in prefix {
        if let Stmt::If(if_stmt) = stmt
            && constant_truth(&if_stmt.test) == Some(true)
        {
            walk_live_statements(&if_stmt.body, visit);
        } else if statement_is_compound(stmt) {
            walk_compound_body_for_credit(stmt, visit);
        } else {
            visit(std::slice::from_ref(stmt));
        }
    }
}

fn walk_compound_body_for_credit(stmt: &Stmt, visit: &mut impl FnMut(&[Stmt])) {
    match stmt {
        Stmt::Try(try_stmt) => walk_live_statements(&try_stmt.body, visit),
        Stmt::TryStar(try_stmt) => walk_live_statements(&try_stmt.body, visit),
        Stmt::With(with_stmt) => walk_live_statements(&with_stmt.body, visit),
        Stmt::AsyncWith(with_stmt) => walk_live_statements(&with_stmt.body, visit),
        Stmt::For(for_stmt) => walk_live_statements(&for_stmt.body, visit),
        Stmt::AsyncFor(for_stmt) => walk_live_statements(&for_stmt.body, visit),
        Stmt::While(while_stmt) => walk_live_statements(&while_stmt.body, visit),
        Stmt::If(if_stmt) if constant_truth(&if_stmt.test) == Some(true) => {
            walk_live_statements(&if_stmt.body, visit);
        }
        _ => {}
    }
}

fn observes_token_in_expr(expr: &Expr, token: &str) -> bool {
    match expr {
        Expr::Name(name) => name.id.as_str() == token,
        Expr::Attribute(attribute) => attribute.attr.as_str() == token,
        Expr::Call(call) => call
            .keywords
            .iter()
            .any(|keyword| keyword.arg.as_deref() == Some(token)),
        _ => false,
    }
}

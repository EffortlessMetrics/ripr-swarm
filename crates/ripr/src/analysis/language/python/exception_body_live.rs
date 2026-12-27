//! Live prefix of an exception assertion's `with` body (#17971, #22171).
//!
//! Python leaves the block on the first raised exception, so statements after
//! the first that can raise never run. Assertion collection already truncates
//! the body there; owner-call and changed-token credit must use the same
//! prefix.

use super::expr_full_name;
use super::message_pin::argument_raise::exception_body_statements_from_gate;
use super::module_constants::visit_exprs_in_statements;
use super::related_tests::{exception_body, exception_body_defers};
use rustpython_parser::ast::{self, Expr, Stmt};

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
    let literal = |value: &Expr| matches!(value, Expr::Constant(_));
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

/// Statements of `body` that can run before the first statement that may raise.
pub(super) fn live_body_prefix(body: &[Stmt]) -> &[Stmt] {
    let end = body
        .iter()
        .position(|stmt| !statement_cannot_raise(stmt))
        .map_or(body.len(), |at| {
            if statement_is_compound(&body[at]) {
                at
            } else {
                at + 1
            }
        });
    &body[..end]
}

/// Whether a call to `callee` appears in the live prefix of an exception
/// assertion's body. `None` when the body cannot be read.
pub(super) fn exception_body_calls_reachable(
    gate_text: &str,
    item_text: &str,
    body_end: Option<usize>,
    callee: &str,
) -> Option<bool> {
    let body_text = exception_body(gate_text, item_text, body_end)?;
    if exception_body_defers(body_text) {
        return Some(false);
    }
    let body = exception_body_statements_from_gate(gate_text, item_text, body_end, false)?;
    Some(calls_callee_in_statements(live_body_prefix(&body), callee))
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

fn calls_callee_in_statements(statements: &[Stmt], callee: &str) -> bool {
    let mut found = false;
    visit_exprs_in_statements(statements, &mut |expr| {
        let Expr::Call(call) = expr else {
            return;
        };
        if call_matches_callee(call, callee) {
            found = true;
        }
    });
    found
}

fn call_matches_callee(call: &ast::ExprCall, callee: &str) -> bool {
    if expr_full_name(call.func.as_ref()).as_deref() == Some(callee) {
        return true;
    }
    match call.func.as_ref() {
        Expr::Attribute(attribute) if attribute.attr.as_str() == callee => true,
        Expr::Name(name) if name.id.as_str() == callee => true,
        _ => false,
    }
}

fn observes_token_in_statements(statements: &[Stmt], token: &str) -> bool {
    let mut found = false;
    visit_exprs_in_statements(statements, &mut |expr| {
        if observes_token_in_expr(expr, token) {
            found = true;
        }
    });
    found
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

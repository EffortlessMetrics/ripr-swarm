//! #17347: peel a shared one-argument call wrapper off both owner versions
//! so the equality-invisibility fold can read the changed payload.
//!
//! `fn to_level(n: usize) -> Option<usize> { level(n.min(4)) }` against its
//! baseline `level(n)` cannot be folded whole: `level` is another function
//! whose body the fold does not see. Calling one function with equal
//! arguments gives equal results, so when both versions are exactly the same
//! call around one payload, equal payloads mean equal owner values. That is
//! invisibility-only evidence: it can say a related test's asserted input
//! reaches no difference, never that one does, because the wrapper may map
//! two different payloads to one value.

use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, ast, ast::HasArgList, ast::HasGenericParams, ast::HasName};

/// The two owner texts rebuilt as functions of the same parameters returning
/// the payload of one shared single-argument call (`level(n)` to
/// `level(n.min(4))`), or `None` when either side is not exactly that shape
/// or the two call different functions.
///
/// The rebuilt function returns the parameters' one shared primitive integer
/// type. A payload of integer parameters, integer literals and the
/// same-typed integer methods the fold evaluates has that type, because Rust
/// converts no integer implicitly; a cast may leave it, so a payload holding
/// `as` refuses. Parameters of several types, or of any non-integer type,
/// refuse too, as do a receiver, a generic parameter, a statement, a
/// turbofish or a callee that is not a plain path. A payload that folds to a
/// `bool` stays unread by the caller, which guards only a declared `bool`
/// payload.
pub(super) fn shared_call_wrapper_payloads(
    current: &str,
    baseline: &str,
) -> Option<(String, String)> {
    let (current_callee, current_payload) = call_wrapper_payload_function(current)?;
    let (baseline_callee, baseline_payload) = call_wrapper_payload_function(baseline)?;
    (current_callee == baseline_callee).then_some((current_payload, baseline_payload))
}

fn call_wrapper_payload_function(body: &str) -> Option<(String, String)> {
    let parse = parse_clean_source_file(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if function.generic_param_list().is_some() || function.where_clause().is_some() {
        return None;
    }
    let param_list = function.param_list()?;
    if param_list.self_param().is_some() {
        return None;
    }
    let mut shared_type: Option<String> = None;
    for param in param_list.params() {
        let ty = param.ty()?.syntax().text().to_string();
        let ty = ty.trim();
        if !is_primitive_integer(ty) || shared_type.as_deref().is_some_and(|seen| seen != ty) {
            return None;
        }
        shared_type = Some(ty.to_string());
    }
    let payload_type = shared_type?;
    let statements = function.body()?.stmt_list()?;
    if statements.statements().next().is_some() {
        return None;
    }
    let ast::Expr::CallExpr(call) = statements.tail_expr()? else {
        return None;
    };
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let callee = callee.syntax().text().to_string();
    let plain_path = callee.split("::").all(|segment| {
        !segment.is_empty()
            && !segment.starts_with(|ch: char| ch.is_ascii_digit())
            && segment
                .chars()
                .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
    });
    if !plain_path {
        return None;
    }
    let mut arguments = call.arg_list()?.args();
    let (Some(payload), None) = (arguments.next(), arguments.next()) else {
        return None;
    };
    if payload
        .syntax()
        .descendants()
        .any(|node| ast::CastExpr::can_cast(node.kind()))
    {
        return None;
    }
    Some((
        callee,
        format!(
            "fn {}{} -> {} {{\n    {}\n}}\n",
            function.name()?.text(),
            param_list.syntax().text(),
            payload_type,
            payload.syntax().text()
        ),
    ))
}

fn is_primitive_integer(ty: &str) -> bool {
    matches!(
        ty,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
    )
}

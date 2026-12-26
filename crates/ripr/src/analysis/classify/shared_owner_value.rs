//! #20712 (RIPR-SPEC-0035): an equality whose two sides are the same reading
//! of one value the changed owner built, `assert_eq!(Size::mib(4).get(),
//! Size::mib(4).0)`. A wrong value reaches both sides and they stay equal.
//!
//! Withheld only when both readings are followed to the owner's value: each
//! side is a chain of fields and one-expression methods, and with the methods
//! written out the two chains are the same code. A chain that computes
//! something else (`Deg::new(370).norm()` against `Deg::new(370)`) tells
//! wrong values apart, so it keeps its credit, and so does a chain with a
//! step that is not read.

use super::activation::function_parameters;
use super::owner_value_sink::parse_expression;
use super::reveal::equality_operands;
use crate::analysis::facts::{FunctionContainer, FunctionSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, SyntaxNode, ast, ast::HasArgList};

/// Whether both sides of the equality `text` start from the same call of
/// `owner` and read the value it returns the same way.
pub(in crate::analysis) fn both_sides_read_one_owner_value(
    text: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let FunctionContainer::Inherent { self_ty } = &owner.item.container else {
        return false;
    };
    let Some([left, right]) = equality_operands(text) else {
        return false;
    };
    let reading = |operand: &str| {
        let operand = parse_expression(operand)?;
        reading_of(&operand, &owner.name, &|name| {
            let mut methods = index.functions().into_iter().filter(|function| {
                function.name == name
                    && matches!(&function.item.container, FunctionContainer::Inherent { self_ty: ty } if ty == self_ty)
            });
            match (methods.next(), methods.next()) {
                (Some(method), None) => Some(method),
                _ => None,
            }
        })
    };
    returns_its_own_type(owner, self_ty).unwrap_or(false)
        && reading(&left)
            .zip(reading(&right))
            .is_some_and(|(left, right)| left == right)
}

fn returns_its_own_type(owner: &FunctionSummary, self_ty: &str) -> Option<bool> {
    let parse = parse_clean_source_file_memoized(owner.body.as_str())?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let returned = function.ret_type()?.ty()?.syntax().text().to_string();
    Some(!owner.item.has_self_param && (returned == "Self" || returned == self_ty))
}

/// The owner call `operand` starts from, and the code that reads its value
/// (`self`), both as tokens. `None` when some step is not read. Only the
/// first method of a chain has a known receiver type, so a method after
/// another step is not followed.
fn reading_of<'a>(
    operand: &ast::Expr,
    owner: &str,
    method: &impl Fn(&str) -> Option<&'a FunctionSummary>,
) -> Option<(String, String)> {
    match operand {
        ast::Expr::ParenExpr(inner) => reading_of(&inner.expr()?, owner, method),
        ast::Expr::RefExpr(inner) => reading_of(&inner.expr()?, owner, method),
        ast::Expr::FieldExpr(access) => {
            let (call, value) = reading_of(&access.expr()?, owner, method)?;
            Some((call, format!("{value} . {}", access.name_ref()?.text())))
        }
        ast::Expr::MethodCallExpr(access) => {
            let (call, value) = reading_of(&access.receiver()?, owner, method)?;
            if value != "self" {
                return None;
            }
            let arguments: Vec<String> = access
                .arg_list()?
                .args()
                .map(|argument| match tokens(argument.syntax()).as_slice() {
                    [only] => only.clone(),
                    several => format!("( {} )", several.join(" ")),
                })
                .collect();
            let read = written_out(method(access.name_ref()?.text().trim())?, &arguments)?;
            Some((call, read))
        }
        ast::Expr::CallExpr(call) => {
            let ast::Expr::PathExpr(callee) = call.expr()? else {
                return None;
            };
            (callee.path()?.segment()?.name_ref()?.text() == owner)
                .then(|| (tokens(call.syntax()).join(" "), "self".to_string()))
        }
        _ => None,
    }
}

/// The one expression of `method` with its parameters replaced.
fn written_out(method: &FunctionSummary, arguments: &[String]) -> Option<String> {
    let parse = parse_clean_source_file_memoized(method.body.as_str())?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let body = function.body()?;
    let read = body.tail_expr()?;
    let parameters = function_parameters(method);
    let binds_or_expands = read.syntax().descendants().any(|node| {
        ast::MacroCall::can_cast(node.kind())
            || ast::ClosureExpr::can_cast(node.kind())
            || ast::BlockExpr::can_cast(node.kind())
    });
    if body.statements().next().is_some()
        || binds_or_expands
        || !method.item.has_self_param
        || parameters.len() != arguments.len()
    {
        return None;
    }
    let mut read = read;
    while let ast::Expr::RefExpr(inner) = &read {
        read = inner.expr()?;
    }
    let mut written: Vec<String> = Vec::new();
    for token in tokens(read.syntax()) {
        let is_member = written.last().is_some_and(|last| last == ".");
        let argument = parameters
            .iter()
            .position(|parameter| *parameter == token)
            .filter(|_| !is_member)
            .and_then(|at| arguments.get(at));
        written.push(argument.cloned().unwrap_or(token));
    }
    Some(written.join(" "))
}

fn tokens(node: &SyntaxNode) -> Vec<String> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect()
}

#[cfg(test)]
mod tests;

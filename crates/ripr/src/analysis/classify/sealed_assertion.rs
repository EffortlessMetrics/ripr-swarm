//! #21140: an assertion on values the test wrote itself.
//!
//! `let k = 7; assert_eq!(k, 7);` holds whatever the changed function does:
//! `k` is immutable, its initializer runs no code of the workspace, and
//! nothing later can change it. Such an assertion confirms no change. It is
//! the literal comparison `assert_eq!(7, 7)` with a name in between.
//!
//! Only values of std types are followed: literals, tuples, arrays, `Some`,
//! `Ok`, `Err`, operators on them, a few argument-free std methods, and one
//! field of a record literal. A whole record, any other call and any constant
//! end the reading, because a workspace `PartialEq`, a function or a changed
//! constant could make the assertion depend on the change.

use super::owner_value_sink::{macro_arguments, parse_expression};
use crate::analysis::extract::assertion_oracle_text;
use crate::analysis::rust_index::TestSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasArgList, HasGenericArgs, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode};

/// Locals followed one through another before the reading gives up.
const LET_DEPTH: usize = 8;

/// Methods of std values that take nothing and answer from the receiver.
const PLAIN_METHODS: [&str; 7] = [
    "clone",
    "is_empty",
    "len",
    "to_owned",
    "to_string",
    "to_vec",
    "as_str",
];

/// Macros that cannot bind a name handed to them.
const PLAIN_MACROS: [&str; 16] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprint",
    "eprintln",
    "format",
    "matches",
    "panic",
    "print",
    "println",
    "stringify",
    "vec",
];

/// Whether every operand `assertion` compares is a value the body of `test`
/// fixes by itself.
pub(in crate::analysis) fn compares_only_the_tests_own_values(
    test: &TestSummary,
    assertion: &str,
) -> bool {
    sealed_operands(&test.body, assertion).unwrap_or(false)
}

fn sealed_operands(body: &str, assertion: &str) -> Option<bool> {
    let ast::Expr::MacroExpr(call) = parse_expression(assertion_oracle_text(assertion)?.trim())?
    else {
        return None;
    };
    let operands = macro_arguments(&call.macro_call()?)?;
    let parse = parse_clean_source_file_memoized(body)?;
    let body = parse.tree().syntax().clone();
    let sealed = |operand: &String| {
        parse_expression(operand).is_some_and(|value| is_sealed(&body, &value, 0))
    };
    Some(!operands.is_empty() && operands.iter().all(sealed))
}

pub(super) fn is_sealed(body: &SyntaxNode, value: &ast::Expr, depth: usize) -> bool {
    let sealed = |part: Option<ast::Expr>| part.is_some_and(|part| is_sealed(body, &part, depth));
    let all = |parts: Vec<ast::Expr>| parts.iter().all(|part| is_sealed(body, part, depth));
    match value {
        ast::Expr::Literal(_) => true,
        ast::Expr::ParenExpr(inner) => sealed(inner.expr()),
        ast::Expr::RefExpr(inner) => inner.mut_token().is_none() && sealed(inner.expr()),
        ast::Expr::PrefixExpr(inner) => sealed(inner.expr()),
        ast::Expr::BinExpr(pair) => {
            !matches!(
                pair.op_kind(),
                None | Some(ast::BinaryOp::Assignment { .. })
            ) && sealed(pair.lhs())
                && sealed(pair.rhs())
        }
        ast::Expr::TupleExpr(tuple) => all(tuple.fields().collect()),
        ast::Expr::ArrayExpr(array) => all(array.exprs().collect()),
        ast::Expr::IndexExpr(index) => sealed(index.base()) && sealed(index.index()),
        ast::Expr::PathExpr(path) => {
            let Some(name) = plain_name(path) else {
                return false;
            };
            name == "None"
                || depth < LET_DEPTH
                    && initializer(body, &name)
                        .is_some_and(|value| is_sealed(body, &value, depth + 1))
        }
        ast::Expr::FieldExpr(field) => {
            let (Some(base), Some(name)) = (field.expr(), field.name_ref()) else {
                return false;
            };
            match record_part(body, &base, name.text(), depth) {
                Some(part) => is_sealed(body, &part, depth + 1),
                None => name.text().parse::<usize>().is_ok() && is_sealed(body, &base, depth),
            }
        }
        ast::Expr::CallExpr(call) => {
            call.expr().is_some_and(|callee| {
                matches!(
                    callee.syntax().text().to_string().as_str(),
                    "Some" | "Ok" | "Err" | "String::from"
                )
            }) && call
                .arg_list()
                .is_some_and(|list| all(list.args().collect()))
        }
        ast::Expr::MethodCallExpr(call) => {
            call.name_ref()
                .is_some_and(|name| PLAIN_METHODS.contains(&name.text()))
                && call
                    .arg_list()
                    .is_some_and(|list| list.args().next().is_none())
                && sealed(call.receiver())
        }
        ast::Expr::MacroExpr(call) => {
            call.macro_call()
                .is_some_and(|call| match macro_name(&call).as_deref() {
                    Some("stringify") => true,
                    Some("vec") => macro_arguments(&call).is_some_and(|items| {
                        items.iter().all(|item| {
                            parse_expression(item).is_some_and(|item| is_sealed(body, &item, depth))
                        })
                    }),
                    _ => false,
                })
        }
        _ => false,
    }
}

/// `v` in `P { v: 0, w: 7 }.v`, or in `p.v` for a local `p` that holds such a
/// literal. An update base may supply the field, so a literal with one is not
/// read.
fn record_part(
    body: &SyntaxNode,
    base: &ast::Expr,
    field: &str,
    depth: usize,
) -> Option<ast::Expr> {
    let record = match base {
        ast::Expr::RecordExpr(record) => record.clone(),
        ast::Expr::PathExpr(path) if depth < LET_DEPTH => {
            match initializer(body, &plain_name(path)?)? {
                ast::Expr::RecordExpr(record) => record,
                _ => return None,
            }
        }
        _ => return None,
    };
    let fields = record.record_expr_field_list()?;
    if fields.spread().is_some() {
        return None;
    }
    fields
        .fields()
        .find(|part| part.field_name().is_some_and(|name| name.text() == field))?
        .expr()
}

/// The initializer of `name` when one immutable plain `let` is all that binds
/// it in the body.
pub(super) fn initializer(body: &SyntaxNode, name: &str) -> Option<ast::Expr> {
    let mut bindings = body
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pattern| {
            pattern
                .name()
                .is_some_and(|bound| bound.text().trim_start_matches("r#") == name)
        });
    let (pattern, None) = (bindings.next()?, bindings.next()) else {
        return None;
    };
    if pattern.mut_token().is_some() || pattern.ref_token().is_some() || pattern.pat().is_some() {
        return None;
    }
    let statement = ast::LetStmt::cast(pattern.syntax().parent()?)?;
    let rebinding = body
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| !macro_name(call).is_some_and(|name| PLAIN_MACROS.contains(&name.as_str())))
        .any(|call| super::reveal::contains_as_whole_word(&call.syntax().text().to_string(), name));
    if statement.let_else().is_some() || rebinding {
        return None;
    }
    statement.initializer()
}

/// The one plain segment of a path, `None` for a qualified or generic path.
pub(super) fn plain_name(path: &ast::PathExpr) -> Option<String> {
    let path = path.path().filter(|path| path.qualifier().is_none())?;
    let segment = path.segment()?;
    if segment.generic_arg_list().is_some() {
        return None;
    }
    Some(
        segment
            .name_ref()?
            .text()
            .trim_start_matches("r#")
            .to_string(),
    )
}

fn macro_name(call: &ast::MacroCall) -> Option<String> {
    Some(call.path()?.segment()?.name_ref()?.text().to_string())
}

#[cfg(test)]
mod tests;

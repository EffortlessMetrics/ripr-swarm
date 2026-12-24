//! A test's own `if <check> { panic!(..) }` on one call's boolean result
//! (#20216): `if !gate(100) { panic!("closed at 100"); }`.
//!
//! The guard fails the test exactly when the call returns the refused
//! boolean, as `assert!(gate(100))` does. This only names the guard and its
//! call. Whether the guard runs, and whether `panic!` is the standard macro,
//! is the shared assertion admission's answer for the guard's key; what the
//! call means is the classifier's.

use super::{DIVERGING_MACROS, StdProcessNames, err_return_guard_key};
use ra_ap_syntax::ast::{self, AstNode, HasArgList, HasAttrs, HasName};
use ra_ap_syntax::{NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken};
use std::collections::BTreeSet;

/// One such guard, admitted by its test's own scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PanicGuard {
    /// The line of the guard's `if`.
    pub(crate) line: usize,
    /// The guard's admission key: never the text of an assertion or of an
    /// Err-return guard.
    pub(crate) key: String,
    /// The called path as written (`gate`, `app::gate`).
    pub(crate) path: String,
    /// The whole call as written.
    pub(crate) call: String,
}

/// The guard `guard` spells, or `None` for any other `if`: one with an
/// `else`, an attribute, a body that is not exactly one `panic!`-family
/// invocation whose arguments only format values, or a condition that is not
/// one whole path call, plain, negated or compared with a boolean literal.
pub(super) fn panic_guard(guard: &ast::IfExpr, line: usize) -> Option<PanicGuard> {
    if guard.else_branch().is_some()
        || guard
            .syntax()
            .descendants()
            .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    let body = guard.then_branch()?;
    if body.modifier().is_some() || body.label().is_some() {
        return None;
    }
    let body = body.stmt_list()?;
    let mut statements = body.statements();
    let only = match (statements.next(), statements.next(), body.tail_expr()) {
        (Some(ast::Stmt::ExprStmt(statement)), None, None) => statement.expr()?,
        (None, None, Some(tail)) => tail,
        _ => return None,
    };
    let ast::Expr::MacroExpr(invocation) = only else {
        return None;
    };
    let invocation = invocation.macro_call()?;
    let name = invocation.path()?.syntax().text().to_string();
    if !DIVERGING_MACROS.contains(&name.as_str()) {
        return None;
    }
    let condition = guard.condition()?;
    let call = tested_call(&condition)?;
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    if !formats_values(&invocation, &call) {
        return None;
    }
    Some(PanicGuard {
        line,
        key: format!(
            "panic {}",
            err_return_guard_key(&condition.syntax().text().to_string())
        ),
        path: callee.path()?.syntax().text().to_string(),
        call: call.syntax().text().to_string(),
    })
}

/// The one call whose boolean result `condition` is, or is the negation of:
/// `f(..)`, `!f(..)`, `f(..) == false`, `true != f(..)`.
fn tested_call(condition: &ast::Expr) -> Option<ast::CallExpr> {
    match condition {
        ast::Expr::CallExpr(call) => call.attrs().next().is_none().then(|| call.clone()),
        ast::Expr::ParenExpr(inner) => tested_call(&inner.expr()?),
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Not) => {
            tested_call(&prefix.expr()?)
        }
        ast::Expr::BinExpr(comparison)
            if matches!(
                comparison.op_kind(),
                Some(ast::BinaryOp::CmpOp(ast::CmpOp::Eq { .. }))
            ) =>
        {
            let (left, right) = (comparison.lhs()?, comparison.rhs()?);
            match (is_boolean(&left), is_boolean(&right)) {
                (false, true) => tested_call(&left),
                (true, false) => tested_call(&right),
                _ => None,
            }
        }
        _ => None,
    }
}

fn is_boolean(expression: &ast::Expr) -> bool {
    matches!(expression, ast::Expr::Literal(literal)
        if matches!(literal.kind(), ast::LiteralKind::Bool(_)))
}

/// Whether the panic's arguments hold no bracketed group but the tested
/// call's own arguments (`panic!("thr(100) was {}", thr(100))`). They run
/// before the panic, so any other call, block or macro there may leave the
/// test first (`panic!("{:?}", std::process::exit(0))`).
fn formats_values(invocation: &ast::MacroCall, call: &ast::CallExpr) -> bool {
    let Some(arguments) = invocation.token_tree() else {
        return false;
    };
    let tested = call.expr().zip(call.arg_list());
    arguments
        .syntax()
        .children()
        .filter_map(ast::TokenTree::cast)
        .all(|group| {
            tested.as_ref().is_some_and(|(callee, list)| {
                group.syntax().text() == list.syntax().text()
                    && called_path(group.syntax()) == callee.syntax().text().to_string()
            })
        })
}

/// The plain path written right before `group` in a token tree.
fn called_path(group: &SyntaxNode) -> String {
    let part = |token: &SyntaxToken| {
        matches!(token.kind(), SyntaxKind::COLON | SyntaxKind::COLON2)
            || token.kind() == SyntaxKind::IDENT
            || token.kind().is_keyword(ra_ap_syntax::Edition::Edition2024)
    };
    let mut parts = Vec::new();
    let mut previous = group.prev_sibling_or_token();
    while let Some(NodeOrToken::Token(token)) = previous {
        if !part(&token) {
            break;
        }
        previous = token.prev_sibling_or_token();
        parts.push(token.text().to_string());
    }
    parts.reverse();
    parts.concat()
}

/// What in one file may end the test run without failing it: a function that
/// reaches a process exit, even on one branch or through another function of
/// the file, and a macro the file declares, whose expansion is not read.
///
/// An exit in a branch before a guard is what [`super::first_execution_exit`]
/// does not see: it reads only one on the root path.
pub(super) struct FileExits {
    functions: BTreeSet<String>,
    macros: BTreeSet<String>,
}

impl FileExits {
    pub(super) fn of_file(file: &SyntaxNode, process: &StdProcessNames) -> Self {
        let macros = file
            .descendants()
            .filter_map(ast::MacroRules::cast)
            .filter_map(|declared| declared.name())
            .map(|name| name.text().to_string())
            .collect();
        let functions = file
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter_map(|function| {
                let name = function.name()?.text().to_string();
                Some((name, function))
            })
            .collect::<Vec<_>>();
        let mut exits = Self {
            functions: BTreeSet::new(),
            macros,
        };
        loop {
            let reached = exits.functions.len();
            for (name, function) in &functions {
                if !exits.functions.contains(name) && exits.reached_from(function, process) {
                    exits.functions.insert(name.clone());
                }
            }
            if exits.functions.len() == reached {
                return exits;
            }
        }
    }

    /// Whether any call or macro in `function` may end the run. Functions are
    /// matched by their last name alone, so a namesake refuses too.
    pub(super) fn reached_from(&self, function: &ast::Fn, process: &StdProcessNames) -> bool {
        function.syntax().descendants().any(|node| {
            if let Some(call) = ast::CallExpr::cast(node.clone()) {
                let Some(callee) = call.expr() else {
                    return false;
                };
                let path: String = callee
                    .syntax()
                    .text()
                    .to_string()
                    .split_whitespace()
                    .collect();
                return process.diverges(path.strip_prefix("::").unwrap_or(&path))
                    || self
                        .functions
                        .contains(path.rsplit("::").next().unwrap_or(&path));
            }
            if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
                return call
                    .name_ref()
                    .is_some_and(|name| self.functions.contains(name.text()));
            }
            ast::MacroCall::cast(node)
                .and_then(|call| call.path())
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|name| self.macros.contains(name.text()))
        })
    }
}

#[cfg(test)]
mod tests;

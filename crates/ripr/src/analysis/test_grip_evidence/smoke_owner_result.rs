//! #17378: a smoke-only assertion on the owner's own call result counts as
//! propagation to the return sink for repo seams.
//!
//! `assert!(discount(500, 100).is_some())` reads the value `discount`
//! returns, so a predicate or return seam inside it reaches a result the
//! test checks; `ripr check` already reads that line as `propagate: yes`.
//! Repo seams treated every smoke-only oracle as unknown propagation, so
//! guided repair refused the case it is best placed to help with and named
//! an analyzer limit as the reason. The check stays loose: observation and
//! discrimination keep their weak grades, and only a probe method applied
//! directly to one owner call counts.

use super::super::classify::qualified_owner_calls_resolve;
use super::super::rust_index::{FunctionSummary, OracleFact, RustIndex, TestSummary};
use super::super::seams::{RepoSeam, SeamKind};
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::OracleKind;
use ra_ap_syntax::ast::{HasArgList, HasGenericArgs};
use ra_ap_syntax::{AstNode, ast};

/// #17378: a smoke-only assertion applied directly to the owner's own call
/// result (`assert!(discount(500, 100).is_some())`) reads the returned value,
/// so the changed value reaches a result the test checks. The check is still
/// loose: observation and discrimination keep their weak grades, and the
/// repair route asks for the exact boundary assertion check names.
pub(super) fn smoke_reads_owner_result(
    seam: &RepoSeam,
    oracle: &OracleFact,
    owner_fn: Option<&FunctionSummary>,
    test: &TestSummary,
    index: &RustIndex,
) -> bool {
    let Some(owner) = owner_fn else {
        return false;
    };
    let shape = match seam.kind() {
        SeamKind::ReturnValue => true,
        SeamKind::PredicateBoundary => {
            condition_of_tail_if(&owner.body, owner.start_line, seam.display_line())
        }
        _ => false,
    };
    shape
        && oracle.kind == OracleKind::SmokeOnly
        && smoke_text_calls_owner(&oracle.text, &owner.name)
        // The call must name this owner, not a same-named rival
        // (`rival::discount(..)`) or a test-local `fn discount`.
        && qualified_owner_calls_resolve(index, owner, test, &oracle.text, oracle.line)
}

/// Whether `line` holds the condition of an `if` (or `else if`) that is the
/// owner body's tail expression, so the predicate selects the returned
/// value. A predicate in a statement `if`, a `match` or a body that does not
/// parse cleanly fails closed.
fn condition_of_tail_if(body: &str, start_line: usize, line: usize) -> bool {
    let Some(parse) = parse_clean_source_file(body) else {
        return false;
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(ast::Expr::IfExpr(mut current)) = function
        .body()
        .and_then(|block| block.stmt_list())
        .and_then(|list| list.tail_expr())
    else {
        return false;
    };
    let Some(relative) = line.checked_sub(start_line) else {
        return false;
    };
    let line_of = |offset: usize| {
        body.get(..offset)
            .map_or(usize::MAX, |head| head.matches('\n').count())
    };
    loop {
        let Some(condition) = current.condition() else {
            return false;
        };
        let range = condition.syntax().text_range();
        let (first, last) = (
            line_of(usize::from(range.start())),
            line_of(usize::from(range.end())),
        );
        if (first..=last).contains(&relative) {
            return true;
        }
        match current.else_branch() {
            Some(ast::ElseBranch::IfExpr(next)) => current = next,
            _ => return false,
        }
    }
}

/// Whether a smoke assertion's text is `assert!(<path::>owner(..).<probe>())`
/// with one owner call whose result the probe method reads directly. The
/// assertion and its operand are matched on the syntax tree, so a delimiter
/// inside a literal argument (`parse(")")`) cannot end the call early.
fn smoke_text_calls_owner(text: &str, owner: &str) -> bool {
    let statement = text.trim().trim_end_matches(';');
    let Some(operand) = sole_expression(statement).and_then(|expr| assert_operand(&expr)) else {
        return false;
    };
    let Some(ast::Expr::MethodCallExpr(probe)) = sole_expression(&operand) else {
        return false;
    };
    let probe_name = probe.name_ref().map(|name| name.text().to_string());
    if !matches!(
        probe_name.as_deref(),
        Some("is_some" | "is_none" | "is_ok" | "is_err")
    ) || probe.generic_arg_list().is_some()
        || probe
            .arg_list()
            .is_none_or(|args| args.args().next().is_some())
    {
        return false;
    }
    let Some(ast::Expr::CallExpr(call)) = probe.receiver() else {
        return false;
    };
    let names_owner = |name: Option<ast::NameRef>| name.is_some_and(|name| name.text() == owner);
    let callee_is_owner = |call: &ast::CallExpr| match call.expr() {
        Some(ast::Expr::PathExpr(path)) => {
            names_owner(path.path().and_then(|path| path.segment()?.name_ref()))
        }
        _ => false,
    };
    if !callee_is_owner(&call) {
        return false;
    }
    let owner_calls = probe
        .syntax()
        .descendants()
        .filter(|node| {
            ast::CallExpr::cast(node.clone()).is_some_and(|call| callee_is_owner(&call))
                || ast::MethodCallExpr::cast(node.clone())
                    .is_some_and(|method| names_owner(method.name_ref()))
        })
        .count();
    owner_calls == 1
}

/// The one expression `text` holds, parsed as the tail of a function body.
/// Text that does not parse cleanly as exactly one expression yields `None`.
fn sole_expression(text: &str) -> Option<ast::Expr> {
    let parse = parse_clean_source_file(&format!("fn __ripr_smoke() {{\n{text}\n}}\n"))?;
    let list = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?
        .body()?
        .stmt_list()?;
    if list.statements().next().is_some() {
        return None;
    }
    list.tail_expr()
}

/// The operand text of a bare `assert!(..)` with exactly one argument.
fn assert_operand(expr: &ast::Expr) -> Option<String> {
    let ast::Expr::MacroExpr(expr) = expr else {
        return None;
    };
    let call = expr.macro_call()?;
    let path = call.path()?;
    if path.qualifier().is_some() || path.segment()?.name_ref()?.text() != "assert" {
        return None;
    }
    let tree = call.token_tree()?;
    let text = tree.syntax().text().to_string();
    let inner = text.strip_prefix('(')?.strip_suffix(')')?;
    Some(inner.to_string())
}

#[cfg(test)]
mod tests;

//! A same-file function that does nothing but run the closure it is given
//! (#9080): `fn scope<F: FnOnce(&())>(f: F) { f(&()) }`.
//!
//! An assertion in a closure handed to such a function runs exactly once on
//! the test thread, and its panic reaches the test, as if it were written in
//! place. Everything is read from the test's own file. A function in another
//! file, a second statement, a condition or a loop around the call, or a name
//! this file could bind twice proves nothing and keeps the refusal.

use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasArgList, HasAttrs, HasModuleItem, HasName},
};

/// The call that hands `closure` to a function of this file whose whole body
/// calls it once.
pub(super) fn local_runner_invocation(
    closure: &ast::ClosureExpr,
    function: &ast::Fn,
) -> Option<ast::CallExpr> {
    let args = super::unparenthesized(closure)
        .parent()
        .and_then(ast::ArgList::cast)?;
    let call = args.syntax().parent().and_then(ast::CallExpr::cast)?;
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    if args.args().count() != 1 || closure.async_token().is_some() {
        return None;
    }
    let name = callee
        .path()?
        .as_single_name_ref()
        .map(|name| name.text().to_string())?;
    let runner = visible_function(&name, function)?;
    runs_its_parameter_once(&runner).then_some(call)
}

/// The one item named `name` in the file, when it is a function in the test's
/// own module or in the inline parent module `use super::*;` brings in.
fn visible_function(name: &str, test: &ast::Fn) -> Option<ast::Fn> {
    let file = test.syntax().ancestors().last()?;
    let mut declared = file
        .descendants()
        .filter_map(ast::Name::cast)
        .filter(|found| found.text().trim_start_matches("r#") == name);
    let (Some(declared), None) = (declared.next(), declared.next()) else {
        return None;
    };
    let runner = ast::Fn::cast(declared.syntax().parent()?)?;
    let imported = file
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter_map(|tree| tree.path()?.segment()?.name_ref())
        .any(|leaf| leaf.text().trim_start_matches("r#") == name);
    // A macro standing where an item can may declare the name again.
    let hidden_items = file
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .any(|call| {
            super::macro_call_is_statement(&call)
                && call
                    .path()
                    .map(|path| path.syntax().text().to_string())
                    .is_none_or(|path| !super::STATEMENT_MACROS.contains(&path.as_str()))
        });
    // A block's glob import wins over the items around the test, so any glob
    // written in the test may supply another function of this name.
    let glob_in_test = test
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .any(|tree| tree.star_token().is_some());
    if imported || hidden_items || glob_in_test {
        return None;
    }
    let module = test.syntax().parent()?;
    let holder = runner.syntax().parent()?;
    (holder == module || super_glob_parent(&module) == Some(holder)).then_some(runner)
}

/// The items of the module around `module`, when `module` is inline and its
/// only glob import is `use super::*;`. A second glob could supply the name.
fn super_glob_parent(module: &SyntaxNode) -> Option<SyntaxNode> {
    let items = ast::ItemList::cast(module.clone())?;
    let mut globs = items.items().filter_map(|item| match item {
        ast::Item::Use(import) => import
            .use_tree()
            .filter(|tree| {
                tree.syntax()
                    .descendants()
                    .filter_map(ast::UseTree::cast)
                    .any(|tree| tree.star_token().is_some())
            })
            .map(|tree| tree.syntax().text().to_string()),
        _ => None,
    });
    let (Some(only), None) = (globs.next(), globs.next()) else {
        return None;
    };
    if only.split_whitespace().collect::<String>() != "super::*" {
        return None;
    }
    module
        .parent()
        .and_then(ast::Module::cast)?
        .syntax()
        .parent()
}

/// Whether `runner` takes one closure and its whole body is one call of it,
/// with arguments that run no code.
fn runs_its_parameter_once(runner: &ast::Fn) -> bool {
    if runner.attrs().next().is_some()
        || runner.async_token().is_some()
        || runner.unsafe_token().is_some()
    {
        return false;
    }
    let parameter = || {
        let list = runner.param_list()?;
        let mut parameters = list.params();
        let (Some(only), None, None) = (parameters.next(), parameters.next(), list.self_param())
        else {
            return None;
        };
        match only.pat()? {
            ast::Pat::IdentPat(pattern) if pattern.at_token().is_none() => {
                Some(pattern.name()?.text().to_string())
            }
            _ => None,
        }
    };
    let body = || {
        let block = runner.body()?;
        if block.modifier().is_some() {
            return None;
        }
        let list = block.stmt_list()?;
        let mut statements = list.statements();
        match (statements.next(), statements.next(), list.tail_expr()) {
            (None, None, Some(tail)) => Some(tail),
            (Some(ast::Stmt::ExprStmt(only)), None, None) => only.expr(),
            _ => None,
        }
    };
    let (Some(parameter), Some(ast::Expr::CallExpr(call))) = (parameter(), body()) else {
        return false;
    };
    let calls_parameter = match call.expr() {
        Some(ast::Expr::PathExpr(callee)) => callee
            .path()
            .and_then(|path| path.as_single_name_ref())
            .is_some_and(|name| name.text() == parameter),
        _ => false,
    };
    calls_parameter
        && call.arg_list().is_some_and(|args| {
            args.args().all(|argument| {
                argument.syntax().descendants().all(|node| {
                    ast::Expr::cast(node).is_none_or(|part| {
                        matches!(
                            part,
                            ast::Expr::Literal(_)
                                | ast::Expr::TupleExpr(_)
                                | ast::Expr::RefExpr(_)
                                | ast::Expr::ParenExpr(_)
                        )
                    })
                })
            })
        })
}

#[cfg(test)]
mod tests;

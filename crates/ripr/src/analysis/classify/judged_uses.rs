//! Whether an assertion that cannot tell two versions apart is all a test does
//! with the changed function (#20444, #20854).
//!
//! `assert_eq!(slug("a b"), 3)` holds with and without a new `.trim()`, but the
//! same test may also check the function in another way: `check(slug(" a"))`,
//! `if slug(" a") != 1 { panic!() }`, a loop on its result, or a call that overflows. The rules
//! that refuse such an assertion therefore apply only when every use of the
//! function in the test is inside an assertion they refuse. A result bound to a
//! local that only those assertions read counts as inside. Any other use,
//! printing included, leaves the reading as it was.
//!
//! The other functions the refused assertion calls are followed the same way.
//! In `if over(10) != 90 { panic!() } assert_eq!(over(10), want())` the `if`
//! pins `over(10)`, so the assertion does check a change of `want`.

use super::owner_value_sink::{macro_arguments, parse_expression};
use super::sealed_assertion::plain_name;
use crate::analysis::extract::assertion_oracle_text;
use crate::analysis::rust_index::{FunctionSummary, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasArgList, HasName};
use ra_ap_syntax::{AstNode, SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};

/// Where one use of the function leads.
enum Use {
    /// Inside an assertion the rules refuse, or nowhere a value is read.
    Judged,
    /// Into the local this pattern binds.
    Bound(String),
    /// Into that local through a method (`slug(" a").strip_prefix('a').unwrap()`)
    /// that may itself check the value.
    Checked(String),
    Elsewhere,
}

/// Whether every use of `owner`, and of each function and local `assertion`
/// compares, is inside an assertion for which `judged` answers yes. A function
/// that returns nothing may also be called as a statement, because such a call
/// has no value to read.
pub(in crate::analysis) fn every_use_is_judged(
    test: &TestSummary,
    owner: &FunctionSummary,
    assertion: &str,
    judged: &dyn Fn(&str) -> bool,
) -> bool {
    every_use_in(
        &test.body,
        &owner.name,
        assertion,
        returns_nothing(&owner.body),
        judged,
    )
    .unwrap_or(false)
}

fn returns_nothing(owner: &str) -> bool {
    parse_clean_source_file_memoized(owner)
        .and_then(|parse| parse.tree().syntax().descendants().find_map(ast::Fn::cast))
        .is_some_and(|function| function.ret_type().is_none())
}

fn every_use_in(
    body: &str,
    owner: &str,
    assertion: &str,
    returns_nothing: bool,
    judged: &dyn Fn(&str) -> bool,
) -> Option<bool> {
    let parse = parse_clean_source_file_memoized(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let block = function.body()?.syntax().clone();
    let mut names = vec![owner.trim_start_matches("r#").to_string()];
    for name in compared_names(assertion).unwrap_or_default() {
        add_name(&mut names, name);
    }
    let mut checked = Vec::new();
    let mut next = 0;
    while let Some(name) = names.get(next).cloned() {
        for token in mentions(&block, &name) {
            match use_at(&token, &block, next == 0 && returns_nothing, judged) {
                Use::Judged => {}
                Use::Bound(local) => add_name(&mut names, local),
                Use::Checked(local) => {
                    checked.push(local.clone());
                    add_name(&mut names, local);
                }
                Use::Elsewhere => return Some(false),
            }
        }
        next += 1;
    }
    // A judged assertion that reads the local answers for the method too.
    // With no such reader the method may be the test's own check.
    Some(checked.iter().all(|local| {
        mentions(&block, local).iter().any(|token| {
            token
                .parent_ancestors()
                .find_map(ast::MacroCall::cast)
                .is_some_and(|call| judged(&call.syntax().text().to_string()))
        })
    }))
}

fn add_name(names: &mut Vec<String>, name: String) {
    if !names.contains(&name) {
        names.push(name);
    }
}

/// The free functions `assertion` calls and the locals it compares whole.
fn compared_names(assertion: &str) -> Option<Vec<String>> {
    let ast::Expr::MacroExpr(call) = parse_expression(assertion_oracle_text(assertion)?.trim())?
    else {
        return None;
    };
    let mut names = Vec::new();
    // Past the two sides come the message arguments.
    for operand in macro_arguments(&call.macro_call()?)?.iter().take(2) {
        let Some(value) = parse_expression(operand) else {
            continue;
        };
        if let ast::Expr::PathExpr(path) = &value {
            names.extend(plain_name(path));
        }
        names.extend(
            value
                .syntax()
                .descendants()
                .filter_map(ast::CallExpr::cast)
                .filter_map(|call| free_callee(&call)),
        );
    }
    Some(names)
}

/// `want` in `want()` and `app::want()`, not a constructor or an associated
/// function of a type.
fn free_callee(call: &ast::CallExpr) -> Option<String> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path = callee.path()?;
    let is_type = |path: &ast::Path| {
        path.segment()
            .and_then(|segment| segment.name_ref())
            .is_none_or(|name| name.text().starts_with(char::is_uppercase))
    };
    if is_type(&path)
        || path
            .qualifier()
            .is_some_and(|qualifier| is_type(&qualifier))
    {
        return None;
    }
    let name = path.segment()?.name_ref()?;
    Some(name.text().trim_start_matches("r#").to_string())
}

/// The tokens of `block` that name `name`, and the strings of a macro call
/// that capture it (`"{name}"`).
fn mentions(block: &SyntaxNode, name: &str) -> Vec<SyntaxToken> {
    let capture = format!("{{{name}");
    block
        .descendants_with_tokens()
        .filter_map(SyntaxElement::into_token)
        .filter(|token| match token.kind() {
            SyntaxKind::IDENT => token.text().trim_start_matches("r#") == name,
            SyntaxKind::STRING => token.text().contains(&capture),
            _ => false,
        })
        .collect()
}

fn use_at(
    token: &SyntaxToken,
    block: &SyntaxNode,
    may_stand_alone: bool,
    judged: &dyn Fn(&str) -> bool,
) -> Use {
    let nodes: Vec<SyntaxNode> = token
        .parent_ancestors()
        .take_while(|node| node != block)
        .collect();
    if let Some(call) = nodes.iter().cloned().find_map(ast::MacroCall::cast) {
        return if judged(&call.syntax().text().to_string()) {
            Use::Judged
        } else {
            Use::Elsewhere
        };
    }
    if token.kind() != SyntaxKind::IDENT || nodes.iter().any(|node| ast::Use::can_cast(node.kind()))
    {
        // A string outside a macro captures nothing; an import runs nothing.
        return Use::Judged;
    }
    let mut passed = false;
    let mut through_method = false;
    for (child, node) in nodes.iter().zip(nodes.iter().skip(1)) {
        if let Some(statement) = ast::LetStmt::cast(node.clone()) {
            let Some(ast::Pat::IdentPat(pattern)) = statement.pat() else {
                return Use::Elsewhere;
            };
            // The name the statement binds, not a use of it.
            if pattern.syntax() == child {
                return Use::Judged;
            }
            return match pattern.name() {
                Some(bound) if statement.let_else().is_none() => {
                    let local = bound.text().trim_start_matches("r#").to_string();
                    if through_method {
                        Use::Checked(local)
                    } else {
                        Use::Bound(local)
                    }
                }
                _ => Use::Elsewhere,
            };
        }
        if ast::ExprStmt::can_cast(node.kind()) {
            return if may_stand_alone && !passed && is_call(child) {
                Use::Judged
            } else {
                Use::Elsewhere
            };
        }
        if !hands_on(node, child) {
            return Use::Elsewhere;
        }
        passed |= is_call(child);
        through_method |= ast::MethodCallExpr::cast(node.clone())
            .and_then(|call| call.receiver())
            .is_some_and(|receiver| receiver.syntax() == child);
    }
    Use::Elsewhere
}

fn is_call(node: &SyntaxNode) -> bool {
    ast::CallExpr::can_cast(node.kind()) || ast::MethodCallExpr::can_cast(node.kind())
}

/// Whether `node` gives the value of its part `child` on without another
/// function, an operator or a branch reading it.
fn hands_on(node: &SyntaxNode, child: &SyntaxNode) -> bool {
    if let Some(call) = ast::CallExpr::cast(node.clone()) {
        let callee = call.expr();
        return callee.as_ref().is_some_and(|callee| {
            callee.syntax() == child
                || matches!(
                    callee.syntax().text().to_string().as_str(),
                    "Some" | "Ok" | "Err"
                )
        });
    }
    if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
        // The function's own name, or the receiver of a method.
        return call
            .arg_list()
            .is_none_or(|arguments| arguments.syntax() != child);
    }
    matches!(
        node.kind(),
        SyntaxKind::NAME_REF
            | SyntaxKind::PATH_SEGMENT
            | SyntaxKind::PATH
            | SyntaxKind::PATH_EXPR
            | SyntaxKind::PAREN_EXPR
            | SyntaxKind::REF_EXPR
            | SyntaxKind::FIELD_EXPR
            | SyntaxKind::ARG_LIST
            | SyntaxKind::IDENT_PAT
    )
}

#[cfg(test)]
mod tests;

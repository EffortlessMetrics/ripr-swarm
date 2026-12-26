//! What a body declares for itself beside its locals: a function, and a
//! closure that a local holds.

use super::reader::bound_names;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, ast, ast::HasAttrs, ast::HasName};

/// The function among the statements of `body`, when it is the only item in
/// there: its own body then names the items of the file. One that calls itself
/// is not read.
pub(super) fn inner_function(body: &ast::BlockExpr) -> Option<ast::Fn> {
    let mut items = body.syntax().descendants().filter_map(ast::Item::cast);
    let (Some(ast::Item::Fn(function)), None) = (items.next(), items.next()) else {
        return None;
    };
    let own = body.stmt_list()?.syntax() == &function.syntax().parent()?;
    let name = function.name()?.text().to_string();
    let named = tokens(function.syntax())
        .filter(|token| *token == name)
        .count();
    (own && function.attrs().next().is_none() && named == 1).then_some(function)
}

/// Whether the closure that `name` holds gives the same wherever it is called:
/// nothing else in `function` has its name, and the locals it reads are never
/// written and share their names with no other.
pub(super) fn stands_still(function: &SyntaxNode, name: &str, closure: &ast::ClosureExpr) -> bool {
    let (mutable, bound) = bound_names(function);
    let bindings = |name: &str| bound.iter().filter(|other| *other == name).count();
    let (_, own) = bound_names(closure.syntax());
    let writes = |name: &String| mutable.contains(name);
    bindings(name) == 1
        && !writes(&name.to_string())
        && tokens(closure.syntax())
            .filter(|token| !own.contains(token))
            .all(|token| bindings(&token) <= 1 && !writes(&token))
}

/// Every name in `node`, those in the operands of a macro included.
fn tokens(node: &SyntaxNode) -> impl Iterator<Item = String> {
    let tokens = node.descendants_with_tokens();
    tokens
        .filter_map(|element| element.into_token())
        .filter(|token| matches!(token.kind(), SyntaxKind::IDENT | SyntaxKind::SELF_KW))
        .map(|token| token.text().to_string())
}

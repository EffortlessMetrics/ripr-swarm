//! Which parameters a changed boundary reads (#21565).
//!
//! A stub tells an open input to meet the boundary (``choose `n` so that
//! n == limit``) only when the boundary's expression reads that parameter.
//! The parsed expression decides: a word of a string, a path segment
//! (`Kind::n`), a field name and a local of the same name are not reads. The
//! tokens of a macro call are read as names where a name can stand.

use super::match_inputs::unraw;
use super::{parse_clean_expression, parse_clean_source_file};
use ra_ap_syntax::ast;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, SyntaxToken, T, TextSize};

/// Whether `boundary`, written at `offset` of `source`, reads the parameter
/// `binding`. A boundary that does not parse reads nothing: the input then
/// keeps its plain fill-in.
pub(super) fn reads_parameter(source: &str, offset: usize, boundary: &str, binding: &str) -> bool {
    let binding = unraw(binding);
    // A `let` chain parses only as a condition.
    let Some(expression) = parse_clean_expression(boundary)
        .or_else(|| parse_clean_expression(&format!("if {boundary} {{}}")))
    else {
        return false;
    };
    let reads = expression
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| {
            token.kind() == SyntaxKind::IDENT
                && unraw(token.text()) == binding
                && reads_a_value(&token)
                && !rebound(&token, binding)
        });
    reads && !rebound_before(source, offset, binding)
}

/// Whether `token` stands where an expression reads a local.
fn reads_a_value(token: &SyntaxToken) -> bool {
    let Some(parent) = token.parent() else {
        return false;
    };
    if parent.kind() == SyntaxKind::TOKEN_TREE {
        return reads_a_value_in_a_macro(token);
    }
    let Some(name) = ast::NameRef::cast(parent) else {
        return false;
    };
    let Some(holder) = name.syntax().parent() else {
        return false;
    };
    // `C { x }` reads `x`; `C { x: base }` names the field.
    if let Some(field) = ast::RecordExprField::cast(holder.clone()) {
        return field.colon_token().is_none();
    }
    ast::PathSegment::cast(holder)
        .and_then(|segment| segment.syntax().parent())
        .and_then(ast::Path::cast)
        .is_some_and(|path| {
            path.qualifier().is_none()
                && path
                    .syntax()
                    .parent()
                    .is_some_and(|user| ast::PathExpr::can_cast(user.kind()))
        })
}

/// The tokens of a macro call have no shape: a name after a single `.`, on
/// either side of a `::` or before a single `:` is not a local. The lexer
/// leaves `..` and `::` as two tokens there.
fn reads_a_value_in_a_macro(token: &SyntaxToken) -> bool {
    let kinds = |first: Option<SyntaxToken>, step: fn(&SyntaxToken) -> Option<SyntaxToken>| {
        let mut kinds = std::iter::successors(first, step)
            .map(|token| token.kind())
            .filter(|kind| !kind.is_trivia());
        (kinds.next(), kinds.next())
    };
    let before = kinds(token.prev_token(), SyntaxToken::prev_token);
    let after = kinds(token.next_token(), SyntaxToken::next_token);
    let range_end = before == (Some(T![.]), Some(T![.]));
    let in_a_path = before == (Some(T![:]), Some(T![:]));
    (before.0 != Some(T![.]) || range_end) && !in_a_path && after.0 != Some(T![:])
}

/// Whether a pattern between `token` and the function around it gives `name`
/// to another value.
fn rebound(token: &SyntaxToken, name: &str) -> bool {
    let at = token.text_range().start();
    let Some(start) = token.parent() else {
        return false;
    };
    start
        .ancestors()
        .take_while(|node| !ast::Fn::can_cast(node.kind()))
        .any(|scope| scope_binds(&scope, at, name))
}

/// Whether `scope` binds `name` for the code at `at` inside it.
fn scope_binds(scope: &SyntaxNode, at: TextSize, name: &str) -> bool {
    let inside = |node: Option<SyntaxNode>| {
        node.is_some_and(|node| node.text_range().contains_inclusive(at))
    };
    let binds = |pattern: Option<ast::Pat>| {
        pattern.is_some_and(|pattern| pattern_binds(pattern.syntax(), name))
    };
    // `if let Some(n) = x && n > 3 { .. }`: later operands and the branch.
    let condition_binds = |condition: Option<ast::Expr>| {
        condition.is_some_and(|condition| {
            condition
                .syntax()
                .descendants()
                .filter_map(ast::LetExpr::cast)
                .any(|chained| chained.syntax().text_range().end() <= at && binds(chained.pat()))
        })
    };
    if let Some(closure) = ast::ClosureExpr::cast(scope.clone()) {
        return closure
            .param_list()
            .is_some_and(|list| list.params().any(|param| binds(param.pat())));
    }
    if let Some(arm) = ast::MatchArm::cast(scope.clone()) {
        return binds(arm.pat());
    }
    if let Some(statements) = ast::StmtList::cast(scope.clone()) {
        return statements.statements().any(|statement| match statement {
            ast::Stmt::LetStmt(local) => {
                local.syntax().text_range().end() <= at && binds(local.pat())
            }
            _ => false,
        });
    }
    if let Some(looped) = ast::ForExpr::cast(scope.clone()) {
        use ra_ap_syntax::ast::HasLoopBody;
        return inside(looped.loop_body().map(|body| body.syntax().clone())) && binds(looped.pat());
    }
    if let Some(branch) = ast::IfExpr::cast(scope.clone()) {
        let other = branch.else_branch().map(|other| match other {
            ast::ElseBranch::Block(block) => block.syntax().clone(),
            ast::ElseBranch::IfExpr(next) => next.syntax().clone(),
        });
        return !inside(other) && condition_binds(branch.condition());
    }
    if let Some(looped) = ast::WhileExpr::cast(scope.clone()) {
        return condition_binds(looped.condition());
    }
    false
}

fn pattern_binds(pattern: &SyntaxNode, name: &str) -> bool {
    use ra_ap_syntax::ast::HasName;
    pattern
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|ident| ident.name())
        .any(|bound| unraw(bound.text()) == name)
}

/// Whether the owner gives `name` to a local before the boundary at `offset`.
fn rebound_before(source: &str, offset: usize, name: &str) -> bool {
    let Some(parse) = parse_clean_source_file(source) else {
        return false;
    };
    TextSize::try_from(offset)
        .ok()
        .and_then(|at| parse.syntax_node().token_at_offset(at).right_biased())
        .is_some_and(|token| rebound(&token, name))
}

#[cfg(test)]
mod tests;

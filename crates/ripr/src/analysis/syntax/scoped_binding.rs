//! Names a function text binds for part of its body only: closure, `for`,
//! `match`-arm, `if let`/`while let` and function parameters (#14508).
//!
//! `LetBindingFact` lists plain `let` bindings, and its readers take every
//! entry as one. These bindings end with their body or arm, so they are read
//! from the text on demand instead of being added to that fact.

use super::ra::push_pattern_binding_names;
use crate::analysis::extract::{extract_pattern_words, mask_comments_and_strings};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, TextRange, TextSize,
    ast::{self, HasLoopBody},
};

/// Whether `body` binds `name` in a closure, loop, arm or parameter list whose
/// scope includes the zero-based line `line` of `body`. Both ends of a scope
/// are inclusive. A text that does not parse may bind anything.
pub(crate) fn scoped_binding_covers_line(body: &str, name: &str, line: usize) -> bool {
    if !body.contains(name) {
        return false;
    }
    // The wrapper's braces share the first line, so lines do not move.
    let wrapped = format!("fn ripr_body() {{ {body}\n}}");
    let Some((text, parse)) = [body, wrapped.as_str()]
        .into_iter()
        .find_map(|text| Some((text, super::parse_clean_source_file_memoized(text)?)))
    else {
        return true;
    };
    let line_at = |offset: TextSize| {
        text.as_bytes()[..usize::from(offset)]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count()
    };
    let covers = |start: TextSize, scope: TextRange| {
        let last = TextSize::from(u32::from(scope.end()).saturating_sub(1));
        line_at(start) <= line && line <= line_at(last)
    };
    parse.tree().syntax().descendants().any(|node| {
        if node.kind() == SyntaxKind::TOKEN_TREE {
            return covers(node.text_range().start(), node.text_range())
                && token_tree_closure_binds(&node, name);
        }
        let Some((patterns, scope)) = scoped_patterns(&node) else {
            return false;
        };
        patterns.iter().any(|pattern| {
            covers(pattern.syntax().text_range().start(), scope) && pattern_binds(pattern, name)
        })
    })
}

/// The patterns `node` binds, and the body or arm they are in scope for.
fn scoped_patterns(node: &SyntaxNode) -> Option<(Vec<ast::Pat>, TextRange)> {
    let params = |list: Option<ast::ParamList>| {
        list.into_iter()
            .flat_map(|list| list.params())
            .filter_map(|param| param.pat())
            .collect()
    };
    // A let chain (`if let Some(x) = .. && cond`) is a binary expression, so
    // read every `let` below the condition.
    let lets = |condition: ast::Expr| {
        condition
            .syntax()
            .descendants()
            .filter_map(ast::LetExpr::cast)
            .filter_map(|item| item.pat())
            .collect()
    };
    let (patterns, scope): (Vec<ast::Pat>, SyntaxNode) =
        if let Some(closure) = ast::ClosureExpr::cast(node.clone()) {
            (
                params(closure.param_list()),
                closure.body()?.syntax().clone(),
            )
        } else if let Some(function) = ast::Fn::cast(node.clone()) {
            (
                params(function.param_list()),
                function.body()?.syntax().clone(),
            )
        } else if let Some(item) = ast::ForExpr::cast(node.clone()) {
            (vec![item.pat()?], item.loop_body()?.syntax().clone())
        } else if let Some(arm) = ast::MatchArm::cast(node.clone()) {
            (vec![arm.pat()?], arm.expr()?.syntax().clone())
        } else if let Some(item) = ast::IfExpr::cast(node.clone()) {
            (
                lets(item.condition()?),
                item.then_branch()?.syntax().clone(),
            )
        } else {
            let item = ast::WhileExpr::cast(node.clone())?;
            (lets(item.condition()?), item.loop_body()?.syntax().clone())
        };
    Some((patterns, scope.text_range()))
}

/// Whether `pattern` binds `name`; a field label (`S { name: value }`) does
/// not. A macro pattern may bind any word in it.
fn pattern_binds(pattern: &ast::Pat, name: &str) -> bool {
    let syntax = pattern.syntax();
    let mut names = Vec::new();
    if syntax
        .descendants()
        .any(|node| ast::MacroPat::can_cast(node.kind()))
    {
        names = extract_pattern_words(&syntax.text().to_string());
    } else {
        push_pattern_binding_names(pattern, &mut names);
    }
    names.iter().any(|bound| bound == name)
}

/// Whether a macro input holds a closure with a parameter named `name`. A
/// macro input has no closure node, so read its masked text for `|params|`.
fn token_tree_closure_binds(tree: &SyntaxNode, name: &str) -> bool {
    let text = mask_comments_and_strings(&tree.text().to_string());
    let mut rest = text.as_str();
    while let Some((_, after)) = rest.split_once('|') {
        let Some((params, next)) = after.split_once('|') else {
            return false;
        };
        let binds = params.split(',').any(|param| {
            let pattern = param.split(':').next().unwrap_or(param);
            extract_pattern_words(pattern)
                .iter()
                .any(|word| word == name)
        });
        if binds {
            return true;
        }
        rest = next;
    }
    false
}

#[cfg(test)]
mod tests;

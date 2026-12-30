//! An unindexed call may dispatch to user code. Work backwards from a field writer:
//! a method used only in direct calls in private, unreferenced unit tests
//! cannot be entered by a different test in the closed source below.
use super::{FunctionContainer, RustIndex};
use crate::analysis::syntax::standard_derive_names;
use ra_ap_syntax::{
    AstNode, SyntaxKind,
    ast::{self, HasAttrs, HasName, HasVisibility},
};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub(super) type TestUses = HashMap<String, HashSet<String>>;

pub(super) fn read(index: &RustIndex) -> Option<TestUses> {
    let files = index.files();
    if files.len() != 1
        || !index.non_utf8_sources.is_empty()
        || !index.include_limitations.is_empty()
    {
        return None;
    }
    let (path, facts) = files.iter().next()?;
    if path != Path::new("src/lib.rs")
        || facts.used_lexical_fallback
        || !index
            .member_crates
            .is_dependency_closed(std::iter::once(path))
    {
        return None;
    }
    let tree = index.source_syntax.get(index, path)?.tree()?;
    if !tree.syntax().descendants().all(closed_node) {
        return None;
    }
    // Count uses as values, captures inside macro token trees, raw names,
    // and declarations as well as calls. Refuse Unicode identifiers until
    // spelling comparison accounts for Rust's normalization.
    let mut mentions = HashMap::<String, usize>::new();
    for token in tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
    {
        let text = token.text().trim_start_matches("r#");
        if token.kind() == SyntaxKind::IDENT && !text.is_ascii() {
            return None;
        }
        if token.kind() == SyntaxKind::IDENT
            || token.kind().is_keyword(ra_ap_syntax::Edition::CURRENT)
        {
            *mentions.entry(text.to_owned()).or_default() += 1;
        }
    }
    let mut calls = HashMap::<String, Vec<String>>::new();
    for test in tree.syntax().descendants().filter_map(ast::Fn::cast) {
        let Some(name) = test.name() else { continue };
        let name = name.text().trim_start_matches("r#");
        if test.visibility().is_some()
            || mentions.get(name) != Some(&1)
            || !test
                .syntax()
                .parent()
                .is_some_and(|n| ast::ItemList::can_cast(n.kind()))
            || !test.attrs().any(|attr| attr.syntax().text() == "#[test]")
        {
            continue;
        }
        let Some(body) = test.body().and_then(|body| body.stmt_list()) else {
            continue;
        };
        for statement in body.statements() {
            if let ast::Stmt::ExprStmt(stmt) = statement
                && let Some(ast::Expr::MethodCallExpr(call)) = stmt.expr()
                && let Some(method) = call.name_ref()
            {
                calls
                    .entry(method.text().trim_start_matches("r#").to_owned())
                    .or_default()
                    .push(name.to_owned());
            }
        }
    }
    let mut uses = TestUses::new();
    for function in index.functions() {
        let name = function.name.as_str();
        if matches!(function.item.container, FunctionContainer::Inherent { .. })
            && !super::IMPLICIT_DISPATCH_METHODS.contains(&name)
            && let Some(callers) = calls.remove(name)
            && mentions.get(name) == Some(&(callers.len() + 1))
        {
            // Every occurrence is the declaration or one of these calls.
            uses.insert(name.to_owned(), callers.into_iter().collect());
        }
    }
    Some(uses)
}

fn closed_node(node: ra_ap_syntax::SyntaxNode) -> bool {
    if let Some(attr) = ast::Attr::cast(node.clone()) {
        let text = attr.syntax().text().to_string();
        return text == "#[test]"
            || crate::analysis::facts::cfg_predicates::attribute_is_plain_test_gate(&text)
            || standard_derive_names(&attr).is_some();
    }
    // Outside APIs (including a subprocess re-entering the test harness by
    // string name) need not leave a reference to the test in this file.
    // The only qualified path admitted here is a simple associated default.
    if let Some(path) = ast::Path::cast(node.clone()) {
        return path.as_single_segment().is_some()
            || path
                .qualifier()
                .is_some_and(|q| q.as_single_name_ref().is_some())
                && path
                    .segment()
                    .and_then(|s| s.name_ref())
                    .is_some_and(|n| n.text() == "default");
    }
    match ast::Item::cast(node.clone()) {
        Some(ast::Item::Fn(function)) => {
            function.abi().is_none() && function.unsafe_token().is_none()
        }
        Some(ast::Item::Module(module)) => module.item_list().is_some(),
        Some(ast::Item::Use(item)) => item
            .use_tree()
            .is_some_and(|tree| tree.syntax().text() == "super::*"),
        Some(ast::Item::Struct(_) | ast::Item::Impl(_)) => true,
        Some(ast::Item::MacroCall(call)) => {
            // Nested macro tokens or items can expand outside the parsed AST.
            call.path().is_some_and(|path| {
                matches!(
                    path.syntax().text().to_string().as_str(),
                    "assert" | "assert_eq" | "assert_ne"
                )
            }) && call.token_tree().is_some_and(|args| {
                args.syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .all(|token| {
                        !matches!(
                            token.kind(),
                            SyntaxKind::BANG
                                | SyntaxKind::COLON
                                | SyntaxKind::COLON2
                                | SyntaxKind::POUND
                                | SyntaxKind::EXTERN_KW
                                | SyntaxKind::UNSAFE_KW
                        )
                    })
            })
        }
        Some(_) => false,
        None => ast::BlockExpr::cast(node).is_none_or(|block| block.unsafe_token().is_none()),
    }
}

//! Declaration-bound call identity only, in the canonical helper-transfer owner.
//! No argument, activation, return, field, collection or oracle transfer occurs.

use crate::analysis::facts::{FunctionSummary, RustIndex};
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::SymbolId;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasAttrs, HasGenericParams, HasName},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::analysis) struct DeclarationSpan {
    pub(in crate::analysis) file: PathBuf,
    pub(in crate::analysis) start: usize,
    pub(in crate::analysis) end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::analysis) struct SelectedInherentCall {
    pub(in crate::analysis) test_name: String,
    pub(in crate::analysis) test_declaration: DeclarationSpan,
    pub(in crate::analysis) call_expression: DeclarationSpan,
    pub(in crate::analysis) callee: SymbolId,
    pub(in crate::analysis) receiver_declaration: DeclarationSpan,
    pub(in crate::analysis) helper: SymbolId,
    pub(in crate::analysis) helper_call_expression: DeclarationSpan,
}

/// Bind one selected test call through a plain inherent method to `helper`.
/// Multiple *other* callers of the helper do not select this test's path.
/// This is an additional identity receipt, not a replacement HelperChain.
pub(in crate::analysis) fn selected_inherent_calls(
    helper: &FunctionSummary,
    index: &RustIndex,
    workspace_complete: bool,
) -> Vec<SelectedInherentCall> {
    let resolve = || -> Option<Vec<SelectedInherentCall>> {
        if !workspace_complete
            || helper.source_role.is_evidence_role()
            || !super::callee_is_unique(&helper.name, index)
        {
            return None;
        }
        let files = index.files();
        let file = files.get(&helper.file)?;
        if file.used_lexical_fallback {
            return None;
        }
        let source = file.source.as_ref();
        let parsed = parse_clean_source_file(source)?;
        let tree = parsed.tree();
        let root = tree.syntax();
        // No import/expansion/type alias resolution is claimed. These guards
        // cover module and body scopes, including hoisted item declarations.
        if root.descendants().any(|node| {
            ast::Use::can_cast(node.kind())
                || ast::ExternCrate::can_cast(node.kind())
                || ast::TypeAlias::can_cast(node.kind())
                || ast::MacroRules::can_cast(node.kind())
                || ast::MacroDef::can_cast(node.kind())
        }) || root.descendants().filter_map(ast::Attr::cast).any(|attr| {
            !matches!(
                attr.simple_name().as_deref(),
                Some("test" | "allow" | "warn" | "deny" | "forbid" | "doc")
            )
        }) || root
            .descendants()
            .any(|node| ast::MacroCall::can_cast(node.kind()))
        {
            return None;
        }
        let helper_fn = indexed_fn(root, source, helper.start_line, &helper.name, &helper.body)?;
        if helper_fn.syntax().parent().as_ref() != Some(root)
            || !plain_sync(&helper_fn)
            || name_count(root, &helper.name) != 1
        {
            return None;
        }
        let mut receipts = Vec::new();
        for test in index.tests().iter().filter(|test| test.file == helper.file) {
            let Some(test_fn) = indexed_fn(root, source, test.start_line, &test.name, &test.body)
            else {
                continue;
            };
            if test_fn.syntax().parent().as_ref() != Some(root)
                || !plain_sync(&test_fn)
                || name_count(root, &test.name) != 1
                || !test_fn
                    .attrs()
                    .any(|attr| attr.simple_name().as_deref() == Some("test"))
            {
                continue;
            }
            let mut selected = Vec::new();
            for caller in index.functions().iter().filter(|caller| {
                caller.file == helper.file && !caller.source_role.is_evidence_role()
            }) {
                let Some(caller_fn) =
                    indexed_fn(root, source, caller.start_line, &caller.name, &caller.body)
                else {
                    continue;
                };
                if !plain_sync(&caller_fn) {
                    continue;
                }
                let Some(implementation) = caller_fn
                    .syntax()
                    .parent()
                    .and_then(|list| list.parent())
                    .and_then(ast::Impl::cast)
                else {
                    continue;
                };
                if implementation.syntax().parent().as_ref() != Some(root)
                    || implementation.trait_().is_some()
                    || implementation.generic_param_list().is_some()
                    || caller_fn
                        .param_list()
                        .is_none_or(|params| params.self_param().is_some())
                {
                    continue;
                }
                let Some(receiver_name) = implementation
                    .self_ty()
                    .map(|ty| ty.syntax().text().to_string())
                else {
                    continue;
                };
                if !super::is_identifier(&receiver_name) || name_count(root, &receiver_name) != 1 {
                    continue;
                }
                let Some(receiver) = root.children().filter_map(ast::Struct::cast).find(|item| {
                    item.name()
                        .is_some_and(|name| name.text() == receiver_name.as_str())
                }) else {
                    continue;
                };
                if receiver.generic_param_list().is_some() {
                    continue;
                }
                // Only one inherent declaration of this exact method on the
                // root type; same-name methods on other types are separate.
                let definitions = root
                    .children()
                    .filter_map(ast::Impl::cast)
                    .filter(|item| {
                        item.self_ty()
                            .is_some_and(|ty| ty.syntax().text() == receiver_name.as_str())
                    })
                    .flat_map(|item| {
                        item.syntax()
                            .descendants()
                            .filter_map(ast::Fn::cast)
                            .collect::<Vec<_>>()
                    })
                    .filter(|function| {
                        function
                            .name()
                            .is_some_and(|name| name.text() == caller.name.as_str())
                    })
                    .count();
                if definitions != 1 {
                    continue;
                }
                let Some(helper_call) =
                    sole_top_level_initializer_call(&caller_fn, &helper.name, root)
                else {
                    continue;
                };
                let qualified = format!("{receiver_name}::{}", caller.name);
                let Some(call) = sole_top_level_initializer_call(&test_fn, &qualified, root) else {
                    continue;
                };
                selected.push(SelectedInherentCall {
                    test_name: test.name.clone(),
                    test_declaration: span(&helper.file, test_fn.syntax()),
                    call_expression: span(&helper.file, call.syntax()),
                    callee: caller.id.clone(),
                    receiver_declaration: span(&helper.file, receiver.syntax()),
                    helper: helper.id.clone(),
                    helper_call_expression: span(&helper.file, helper_call.syntax()),
                });
            }
            // A receipt must select one path for this test, never conflate
            // multiple qualified caller paths just because the helper agrees.
            if selected.len() == 1 {
                receipts.extend(selected);
            }
        }
        Some(receipts)
    };
    resolve().unwrap_or_default()
}

fn span(file: &std::path::Path, node: &SyntaxNode) -> DeclarationSpan {
    DeclarationSpan {
        file: file.to_path_buf(),
        start: usize::from(node.text_range().start()),
        end: usize::from(node.text_range().end()),
    }
}

fn name_count(root: &SyntaxNode, name: &str) -> usize {
    root.descendants()
        .filter_map(ast::AnyHasName::cast)
        .filter_map(|item| item.name())
        .filter(|item| item.text().trim_start_matches("r#") == name.trim_start_matches("r#"))
        .count()
}

fn plain_sync(function: &ast::Fn) -> bool {
    function.async_token().is_none()
        && function.generic_param_list().is_none()
        && function.body().is_some()
        && function.syntax().descendants().all(|node| {
            !ast::ClosureExpr::can_cast(node.kind())
                && ast::BlockExpr::cast(node).is_none_or(|block| block.async_token().is_none())
        })
}

fn indexed_fn(
    root: &SyntaxNode,
    source: &str,
    line: usize,
    name: &str,
    body: &str,
) -> Option<ast::Fn> {
    let mut candidates = root
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            let Some(token) = function.fn_token() else {
                return false;
            };
            let start = usize::from(token.text_range().start());
            let end = usize::from(function.syntax().text_range().end());
            function.name().is_some_and(|item| item.text() == name)
                && source[..start]
                    .bytes()
                    .filter(|byte| *byte == b'\n')
                    .count()
                    + 1
                    == line
                && source.get(start..end) == Some(body)
        });
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

fn sole_top_level_initializer_call(
    function: &ast::Fn,
    callee: &str,
    root: &SyntaxNode,
) -> Option<ast::CallExpr> {
    let body = function.body()?;
    // Closed bodies require declaration-bound static calls. Type anchors and
    // instance-method calls would need a separate callable resolver.
    if body.syntax().descendants().any(|node| {
        ast::TypeAnchor::can_cast(node.kind()) || ast::MethodCallExpr::can_cast(node.kind())
    }) {
        return None;
    }
    // Every direct invocation needs a declaration-bound callee. Computed,
    // external and value-bound calls can hide aliases of any name.
    if body
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .any(|call| !matches!(call.expr(), Some(ast::Expr::PathExpr(_))))
    {
        return None;
    }
    let expected: Vec<_> = callee.split("::").collect();
    let mut selected = None;
    for expression in body.syntax().descendants().filter_map(ast::PathExpr::cast) {
        let names = path_names(expression.path()?)?;
        let local = if matches!(names.first().map(String::as_str), Some("self" | "crate")) {
            &names[1..]
        } else {
            &names[..]
        };
        if local
            .iter()
            .map(String::as_str)
            .eq(expected.iter().copied())
        {
            if selected.replace(expression).is_some() {
                return None;
            }
        } else {
            let direct_call = expression
                .syntax()
                .parent()
                .and_then(ast::CallExpr::cast)
                .is_some_and(|call| {
                    call.expr()
                        .is_some_and(|callee| callee.syntax() == expression.syntax())
                });
            if (names.len() > 1 || direct_call) && !source_bound_root_callable(root, &names) {
                return None;
            }
        }
    }
    // Count equivalent root spellings and function-value escapes before
    // admitting a supported direct call. Trivia is never identity authority.
    let reference = selected?;
    let path = reference.path()?;
    if path.syntax().descendants().any(|node| {
        ast::GenericArgList::can_cast(node.kind())
            || ast::NameRef::cast(node).is_some_and(|name| name.text().starts_with("r#"))
    }) || path_names(path.clone())?
        .iter()
        .map(String::as_str)
        .ne(expected.iter().copied())
        || path
            .syntax()
            .descendants()
            .filter_map(ast::Path::cast)
            .any(|part| {
                part.qualifier().is_none()
                    && (part.coloncolon_token().is_some()
                        || part
                            .segment()
                            .is_some_and(|segment| segment.coloncolon_token().is_some()))
            })
    {
        return None;
    }
    let call = reference.syntax().parent().and_then(ast::CallExpr::cast)?;
    if !call
        .expr()
        .is_some_and(|expr| expr.syntax() == reference.syntax())
    {
        return None;
    }
    // `?` evaluates this exact call before testing its result. Retain the call
    // identity only; successful Result payload transport is still unknown.
    let initializer = call
        .syntax()
        .parent()
        .and_then(ast::TryExpr::cast)
        .map_or_else(
            || call.syntax().clone(),
            |expression| expression.syntax().clone(),
        );
    let declaration = initializer.parent().and_then(ast::LetStmt::cast)?;
    // A discarded result supplies no selected caller-local binding. Further
    // observation/survival of a named binding remains unestablished here.
    let binding = declaration
        .pat()
        .and_then(|pat| ast::IdentPat::cast(pat.syntax().clone()))?;
    binding.name()?;
    (declaration
        .initializer()
        .is_some_and(|expr| expr.syntax() == &initializer)
        && declaration.syntax().parent() == body.stmt_list().map(|list| list.syntax().clone()))
    .then_some(call)
}

fn source_bound_root_callable(root: &SyntaxNode, names: &[String]) -> bool {
    match names {
        [name] => {
            if name_count(root, name) != 1 {
                return false;
            }
            root.children().filter_map(ast::Fn::cast).any(|function| {
                function
                    .name()
                    .is_some_and(|declared| declared.text() == name.as_str())
                    && plain_sync(&function)
                    && !function
                        .attrs()
                        .any(|attr| attr.simple_name().as_deref() == Some("test"))
            })
        }
        [receiver, method] => root_inherent_function(root, receiver, method),
        _ => false,
    }
}

fn root_inherent_function(root: &SyntaxNode, receiver: &str, method: &str) -> bool {
    if name_count(root, receiver) != 1
        || !root.children().filter_map(ast::Struct::cast).any(|item| {
            item.generic_param_list().is_none()
                && item.name().is_some_and(|name| name.text() == receiver)
        })
    {
        return false;
    }
    // A distinct nominal type can expose the selected function through an
    // associated constant or trait item. Bind the member declaration itself;
    // no function-pointer value or trait resolution is claimed here.
    let mut members = root
        .children()
        .filter_map(ast::Impl::cast)
        .filter(|item| {
            item.self_ty()
                .is_some_and(|ty| ty.syntax().text() == receiver)
        })
        .flat_map(|implementation| {
            implementation
                .assoc_item_list()
                .into_iter()
                .flat_map(|items| items.assoc_items())
                .map(move |item| (implementation.clone(), item))
        })
        .filter(|(_, item)| {
            ast::AnyHasName::cast(item.syntax().clone())
                .and_then(|named| named.name())
                .is_some_and(|name| name.text().trim_start_matches("r#") == method)
        });
    let Some((implementation, ast::AssocItem::Fn(function))) = members.next() else {
        return false;
    };
    members.next().is_none()
        && implementation.trait_().is_none()
        && implementation.generic_param_list().is_none()
        && plain_sync(&function)
        && !function
            .attrs()
            .any(|attr| attr.simple_name().as_deref() == Some("test"))
        && function
            .param_list()
            .is_some_and(|params| params.self_param().is_none())
}

fn path_names(path: ast::Path) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let mut remaining = Some(path);
    while let Some(part) = remaining {
        let name = part.segment()?.name_ref()?.text().to_string();
        names.push(name.strip_prefix("r#").unwrap_or(&name).to_owned());
        remaining = part.qualifier();
    }
    names.reverse();
    Some(names)
}

#[cfg(test)]
mod tests;

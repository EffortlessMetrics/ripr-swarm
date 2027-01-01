//! #20607: a helper that declares a `fn` of its own is still plain when that
//! `fn` cannot stand in for anything the helper lends its caller.

use super::FunctionFact;
use crate::analysis::extract::{
    equality_assertion_arguments, mask_comments_and_strings, outer_assertion_condition,
};
use crate::analysis::facts::{CallFact, OracleFact};
use crate::analysis::syntax::parse_clean_source_file;
use crate::analysis::syntax::run_memo::{Product, memoize_with};
use ra_ap_syntax::{AstNode, ast, ast::HasName};

/// Whether every `fn` nested in `helper` is one the parser sees and holds no
/// call, macro, closure or item of its own: nothing inside it can be lent as a
/// call or an assertion the test makes. A macro-made `fn` is not seen, so its
/// name is left over and the helper stays refused.
pub(super) fn nested_fns_are_inert(helper: &FunctionFact) -> bool {
    if helper.nested_fn_names.is_empty() {
        return true;
    }
    // Asked once per test that calls the helper, so the run memo keeps the
    // answer of its one parse (#8629).
    memoize_with(
        Product::InertNestedFns,
        0,
        &helper.nested_fn_names.join("\0"),
        &helper.body,
        || parsed_nested_fns_are_inert(helper),
    )
}

fn parsed_nested_fns_are_inert(helper: &FunctionFact) -> bool {
    let Some(parse) = parse_clean_source_file(&helper.body) else {
        return false;
    };
    let root = parse.tree();
    let mut functions = root.syntax().descendants().filter_map(ast::Fn::cast);
    if functions.next().is_none() {
        return false;
    }
    let mut seen = Vec::new();
    for nested in functions {
        let (Some(name), Some(body)) = (nested.name(), nested.body()) else {
            return false;
        };
        if body.syntax().descendants().any(|node| {
            ast::CallExpr::can_cast(node.kind())
                || ast::MethodCallExpr::can_cast(node.kind())
                || ast::MacroCall::can_cast(node.kind())
                || ast::ClosureExpr::can_cast(node.kind())
                || ast::Item::can_cast(node.kind())
        }) {
            return false;
        }
        seen.push(name.text().to_string());
    }
    helper
        .nested_fn_names
        .iter()
        .all(|name| seen.contains(name))
}

/// Whether `call` runs a `fn` the helper declares itself, never the function
/// of that name the test could reach.
pub(super) fn names_nested_fn(helper: &FunctionFact, call: &CallFact) -> bool {
    helper.nested_fn_names.contains(&call.name)
}

/// Whether what `assertion` checks reads a `fn` the helper declares itself.
/// The failure message after the checked operands reads nothing the change
/// can move.
pub(super) fn checks_nested_fn(helper: &FunctionFact, assertion: &OracleFact) -> bool {
    if helper.nested_fn_names.is_empty() {
        return false;
    }
    let checked = equality_assertion_arguments(&assertion.text)
        .map(|arguments| arguments.into_iter().take(2).collect::<Vec<_>>().join(", "))
        .or_else(|| outer_assertion_condition(&assertion.text))
        .unwrap_or_else(|| assertion.text.clone());
    mask_comments_and_strings(&checked)
        .split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .any(|word| helper.nested_fn_names.iter().any(|name| name == word))
}

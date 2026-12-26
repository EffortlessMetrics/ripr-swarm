//! A receiver a test builds with its own factory helper (#5330).
//!
//! semver's integration tests write `let r = req(text); r.min_version()`,
//! where `tests/util/mod.rs` holds `pub(super) fn req(text: &str) ->
//! VersionReq`. The declared return type is the receiver's type, so no body of
//! the helper has to be read. Only the method-entry reach route reads this,
//! and only for a method that delegates to the free function of its own name:
//! every other entry keeps leaving an unannotated factory receiver untyped.
//!
//! Fail-closed admit, all of:
//!
//! - the initializer is a bare call `name(..)` of a name the test body binds
//!   no local of;
//! - the name is one free function of the test: either the one top-level `fn`
//!   of that name in the test's own file, imported by no `use`, or the helper
//!   of a mounted module that [`module_helper`] admits; it is `cfg`-free and
//!   not generic;
//! - its declared return type is spelled exactly as the entry's impl type;
//! - in the helper's own file that name binds the entry's type, by the same
//!   identity authority that binds it for a test.

use super::{MethodEntryHop, impl_identity_is_shadowed, module_helper};
use crate::analysis::facts::{FunctionContainer, TestFact};
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList, HasGenericArgs, HasGenericParams, HasModuleItem, HasName},
};

/// Whether `initializer`, in `test`'s body, is a call of a factory helper that
/// returns a value of the entry's impl type.
pub(super) fn initializer_builds_type(
    initializer: &ast::Expr,
    test: &TestSummary,
    entry: &MethodEntryHop<'_>,
    index: &RustIndex,
) -> bool {
    let ast::Expr::CallExpr(call) = initializer else {
        return false;
    };
    if call.arg_list().is_none() {
        return false;
    }
    let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
        return false;
    };
    let Some(path) = callee.path() else {
        return false;
    };
    let Some(segment) = path.segment() else {
        return false;
    };
    if path.qualifier().is_some() || segment.generic_arg_list().is_some() {
        return false;
    }
    let Some(name) = segment.name_ref() else {
        return false;
    };
    let name = name.text().to_string();
    if is_parameter_of(&test.body, &name) {
        return false;
    }
    let mut helpers = index.functions().iter().filter(|function| {
        function.name == name
            && function.item.container == FunctionContainer::Free
            && (is_sole_own_file_helper(test, function, index)
                || module_helper::test_calls_module_helper(test, function, index))
    });
    let Some(helper) = helpers.next().cloned() else {
        return false;
    };
    helpers.next().is_none() && returns_entry_type(&helper, entry, index)
}

/// Whether a parameter of the function `body` declares binds `name`, or the
/// parameters cannot be read: a parameter shadows the file's helper.
fn is_parameter_of(body: &str, name: &str) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(body) else {
        return true;
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return true;
    };
    function.param_list().is_some_and(|list| {
        list.syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .any(|pat| pat.name().is_some_and(|bound| bound.text() == name))
    })
}

/// Whether `helper` is the one item of its name a bare call in `test`'s file
/// can mean: a top-level `fn` of that file, beside a top-level test, that no
/// import of the file also names.
fn is_sole_own_file_helper(
    test: &TestSummary,
    helper: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    if helper.file != test.file
        || helper.start_line == test.start_line
        || helper.attrs.iter().any(|attr| attr.contains("cfg"))
    {
        return false;
    }
    let Some(facts) = index.files().get(&test.file) else {
        return false;
    };
    let source = &facts.source;
    if !crate::analysis::classify::call_identity::file_attributes_preserve_items(index, &test.file)
        || crate::analysis::classify::call_identity::source_may_splice_items(source, true)
        || super::super::reveal::flattened_use_paths(source)
            .iter()
            .any(|import| {
                import.alias.as_deref() == Some(helper.name.as_str())
                    || import.path.rsplit("::").next() == Some(helper.name.as_str())
            })
    {
        return false;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    // The test and the helper are both items of the file's root scope, so no
    // inner module or block gives the bare name another meaning.
    let top_level = |wanted: &str| {
        parse
            .tree()
            .items()
            .filter(|item| {
                ast::AnyHasName::cast(item.syntax().clone())
                    .and_then(|item| item.name())
                    .is_some_and(|name| name.text() == wanted)
            })
            .map(|item| matches!(item, ast::Item::Fn(_)))
            .collect::<Vec<_>>()
            == [true]
    };
    top_level(&test.name) && top_level(&helper.name)
}

fn returns_entry_type(
    helper: &FunctionSummary,
    entry: &MethodEntryHop<'_>,
    index: &RustIndex,
) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&helper.body) else {
        return false;
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let returns = function
        .ret_type()
        .and_then(|ret| ret.ty())
        .map(|ty| ty.syntax().text().to_string());
    if function.generic_param_list().is_some()
        || function.async_token().is_some()
        || returns.as_deref().map(str::trim) != Some(entry.self_type.as_str())
    {
        return false;
    }
    let shaped = TestFact {
        name: helper.name.clone(),
        file: helper.file.clone(),
        start_line: helper.start_line,
        end_line: helper.end_line,
        body: helper.body.clone(),
        calls: helper.calls.clone(),
        assertions: Vec::new(),
        literals: helper.literals.clone(),
        attrs: helper.attrs.clone(),
        nested_fn_names: helper.nested_fn_names.clone(),
        let_bindings: helper.let_bindings.clone(),
        generated: None,
    };
    // Only the type name is read here: the helper makes no method call, so
    // the traits its file imports cannot change which method the test runs.
    entry
        .identity
        .binds_assoc_entry_type(&shaped, index, &entry.caller.name)
        && !impl_identity_is_shadowed(
            &shaped,
            entry.caller,
            &entry.self_type,
            index
                .files()
                .get(&helper.file)
                .map(|facts| facts.data().source.as_ref()),
            index,
        )
}

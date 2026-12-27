//! A receiver built by a bare call of a free function (#20447).
//!
//! `fn version(text: &str) -> Version { Version::parse(text).unwrap() }` is how
//! most Rust tests build their values. Whatever its body does, the compiler
//! holds `version(..)` to the return type it declares, so
//! `version("1.0.0").is_prerelease()` calls the same method as
//! `let v: Version = version("1.0.0"); v.is_prerelease()`, which the
//! annotation already types. Only the type is read here: the value the
//! function builds stays unknown, as it does for the annotated form.
//!
//! Fail-closed, all of:
//!
//! - the whole expression is `name(..)`, with a lower-case plain name;
//! - the bare name provably reaches one indexed function: for a function of
//!   the test's own file by the same-file helper identity, for any other by
//!   the owner-pin call authority or the shared
//!   test module reading (`mod util; use util::version;`; imports, globs, twins, local bindings,
//!   `cfg` gates and unindexed definitions refuse there);
//! - the function is an ordinary one: free, not `async`, no generic
//!   parameters, and only attributes that expand to nothing;
//! - its declared return type is one plain name, and that name, read in the
//!   function's own scope and never the test's, meets every refusal an
//!   annotation meets and is declared once in the workspace.

use super::{
    ForeignImport, OwnerPinSyntax, OwnerScope, ReceiverType, binds_outside_let, bound_by_macro,
    contains_as_whole_word, free_call_reaches_definition, function_declaration_is_async,
    is_plain_identifier, matching_close, named_or_slice, same_file_free_helper_call_reaches_owner,
    test_body_shadows_owner, workspace_type_name_count,
};
use crate::analysis::classify::related_tests::test_root_binds_module_function;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, inert_attribute::attribute_is_inert_builtin};
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasGenericParams},
};
use std::path::Path;

/// The type of `initializer` when it is one bare call of a free function that
/// declares it.
pub(super) fn factory_receiver_type(
    initializer: &str,
    test: &TestSummary,
    index: &RustIndex,
    owner: OwnerScope<'_>,
    syntax: &OwnerPinSyntax,
) -> Option<ReceiverType> {
    called_function_type(bare_call_name(initializer)?, test, index, owner, syntax)
}

/// The type a bare call `name(..)` in `test` builds, as [`factory_receiver_type`]
/// reads it.
fn called_function_type(
    name: &str,
    test: &TestSummary,
    index: &RustIndex,
    owner: OwnerScope<'_>,
    syntax: &OwnerPinSyntax,
) -> Option<ReceiverType> {
    let functions = index.functions();
    let positions = index
        .call_identity_memos
        .function_positions_named(index, name);
    // The type is read first: it is a small parse, and the call's identity
    // may scan the workspace.
    positions
        .iter()
        .filter_map(|&position| functions.get(position))
        .find_map(|function| {
            let returned = declared_plain_return(function, index)?;
            bare_call_reaches(test, function, index, syntax)
                .then(|| type_in_function_scope(&returned, function, index, owner))
        })
        .flatten()
}

/// Whether a bare call `name(..)` in `test` builds a `type_name`. The relation
/// of a test to a method asks this for a helper whose name another item of the
/// workspace shares: a second test file's copy of it, or the constructor it
/// wraps (`fn parse(..) -> V { V::parse(..).unwrap() }`).
pub(in crate::analysis::classify) fn called_function_builds(
    name: &str,
    type_name: &str,
    test: &TestSummary,
    index: &RustIndex,
    owner: OwnerScope<'_>,
    syntax: &OwnerPinSyntax,
) -> bool {
    matches!(
        called_function_type(name, test, index, owner, syntax),
        Some(ReceiverType::Named(built)) if built == type_name
    )
}

/// The receiver of `helper(..).name(` when `operand` starts with one bare call
/// and the method call follows it directly. Argument readers find the owner's
/// call by its literal `name(`, so a receiver that spells the owner's name
/// would lend them its own call: it refuses.
pub(super) fn called_receiver<'a>(operand: &'a str, name: &str) -> Option<&'a str> {
    let masked = mask_comments_and_strings(operand);
    let close = matching_close(&masked, masked.find('(')?, b'(', b')')?;
    let receiver = &operand[..=close];
    bare_call_name(receiver)?;
    let method = operand[close + 1..].strip_prefix('.')?;
    (method.starts_with(name)
        && method[name.len()..].starts_with('(')
        && !contains_as_whole_word(receiver, name))
    .then_some(receiver)
}

/// The callee of an expression that is exactly `name(..)`.
fn bare_call_name(expression: &str) -> Option<&str> {
    let open = expression.find('(')?;
    let name = expression[..open].trim();
    if !is_plain_identifier(name)
        || !name.starts_with(|first: char| first.is_ascii_lowercase() || first == '_')
    {
        return None;
    }
    let masked = mask_comments_and_strings(expression);
    matching_close(&masked, open, b'(', b')')
        .is_some_and(|close| masked[close + 1..].trim().is_empty())
        .then_some(name)
}

fn bare_call_reaches(
    test: &TestSummary,
    function: &FunctionSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    if function.file == test.file {
        same_file_free_helper_call_reaches_owner(test, function, None, index, syntax)
    } else {
        free_call_reaches_definition(test, function, None, index, syntax, false)
            || (!body_may_bind(test, &function.name)
                && test_root_binds_module_function(test, function, index))
    }
}

/// Whether anything in the test's own body may bind `name`.
fn body_may_bind(test: &TestSummary, name: &str) -> bool {
    let masked = mask_comments_and_strings(&test.body);
    test_body_shadows_owner(test, name)
        || binds_outside_let(&masked, name)
        || bound_by_macro(&masked, name)
}

/// The one plain type name an ordinary free function declares it returns.
fn declared_plain_return(function: &FunctionSummary, index: &RustIndex) -> Option<String> {
    if function.item.container != FunctionContainer::Free
        || function.item.has_self_param
        || !function.item.has_body
        || function_declaration_is_async(function, index) != Some(false)
        || !function.attrs.iter().all(|attr| attribute_is_inert(attr))
    {
        return None;
    }
    let parse = parse_clean_source_file(&function.body)?;
    let declared = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    if declared.generic_param_list().is_some() {
        return None;
    }
    let returned = declared.ret_type()?.ty()?.syntax().text().to_string();
    is_plain_identifier(&returned).then_some(returned)
}

/// Whether an attribute's text is one the compiler resolves to nothing. Any
/// other one may be a macro that rewrites the function.
fn attribute_is_inert(attribute: &str) -> bool {
    parse_clean_source_file(&format!("{attribute}\nfn item() {{}}"))
        .and_then(|parse| parse.tree().syntax().children().find_map(ast::Fn::cast))
        .is_some_and(|item| item.attrs().all(|attr| attribute_is_inert_builtin(&attr)))
}

/// `returned` as the function's own file and module bind it.
fn type_in_function_scope(
    returned: &str,
    function: &FunctionSummary,
    index: &RustIndex,
    owner: OwnerScope<'_>,
) -> Option<ReceiverType> {
    let source: Option<&str> = index
        .files()
        .get(&function.file)
        .map(|facts| facts.data().source.as_ref());
    let imports_foreign: ForeignImport<'_> = &|_: &Path, name: &str| {
        source.is_none_or(|source| {
            crate::analysis::classify::reveal::file_imports_foreign_callee_name(
                source,
                name,
                &index.package_names,
            )
        })
    };
    let scope = crate::analysis::classify::helper_transfer::function_as_test_fact(function);
    named_or_slice(returned, &scope, source, index, imports_foreign, owner)
        .filter(|_| workspace_type_name_count(returned, index) == 1)
}

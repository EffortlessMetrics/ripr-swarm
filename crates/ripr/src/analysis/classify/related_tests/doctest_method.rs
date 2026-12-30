//! A doc example that calls an inherent method on a value of its own type
//! (#17427).
//!
//! rustdoc compiles each runnable doc example as its own crate that depends
//! on the library, so an example such as
//!
//! ```text
//! impl Meters {
//!     /// let m = Meters(2);
//!     /// assert_eq!(m.doubled(), 4);
//!     pub fn doubled(&self) -> u32 { .. }
//! }
//! ```
//!
//! runs `Meters::doubled`. A free-function example is admitted by
//! `call_identity::doctest_calls_free_owner`; before this module every method
//! example was skipped, so a method tested only by its own doc example read
//! `no_static_path`.
//!
//! The admission is narrow and fails closed. A method spelling alone is not
//! type identity, so a doc example relates to the method only when:
//!
//! - the owner is an inherent method (`impl Type { .. }`), not a trait,
//!   trait-impl, local or unestablished function;
//! - the example is registered from the owner's own file (registration
//!   already refuses `ignore`, `no_run`, `compile_fail`, `should_panic` and
//!   every other non-running fence);
//! - every captured call of the method name in the example is a receiver
//!   call (`x.method(..)`): a path or UFCS spelling is not read here;
//! - each receiver is established as a value of the owner's impl type by the
//!   shared owner-pin receiver reader (`receivers_are_entry_type`): a local
//!   bound by that type's constructor, or an inline constructor. A receiver
//!   of another type (a `Vec`, a second workspace type, an unannotated
//!   parameter or field) is not;
//! - the call is not shadowed: the name is not a second workspace function
//!   and the file imports no rival under it;
//! - the example binds the type name to the library itself. rustdoc adds no
//!   `use` to an example, so the owner must be a root item of its package's
//!   `src/lib.rs`, the example must import the type as `lib::Type` or
//!   `lib::*` under one of the library's import names (not rebound by the
//!   example), every other `use` that could bind the name (a leaf, a rename
//!   or a glob) must be one of those, and the example must declare no item
//!   of that name.
//!
//! A doc-prose or comment mention is no call fact, so it never admits.
//! Whether the example also observes the result stays the existing oracle
//! rules' decision.

use super::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::classify::{call_identity, helper_transfer, owner_pin};
use crate::analysis::facts::FunctionContainer;
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasName};
use std::path::PathBuf;

/// Whether `test`, a registered doc example, calls the inherent method
/// `owner` on a receiver established as a value of the owner's impl type.
pub(super) fn doctest_calls_inherent_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if !matches!(owner.item.container, FunctionContainer::Inherent { .. })
        || owner.name.is_empty()
        || test.file != owner.file
        || index.doctest_source(test).is_none()
    {
        return false;
    }
    let Some(type_name) = helper_transfer::impl_self_type(owner) else {
        return false;
    };
    let mut calls = test
        .calls
        .iter()
        .filter(|call| call.name == owner.name)
        .peekable();
    calls.peek().is_some()
        && calls.all(|call| {
            let line = call.text.as_str();
            helper_transfer::mentions_only_as_receiver_call(line, &owner.name)
                && !helper_transfer::test_call_is_shadowed(index, test, &owner.name, call.line)
                && helper_transfer::receivers_are_entry_type(
                    index,
                    test,
                    owner,
                    line,
                    &super::super::owner_pin::OwnerPinSyntax::default(),
                )
        })
        && example_imports_owner_type(index, owner, test, &type_name)
}

/// Whether the example binds `type_name` only to the owner's own type: the
/// root item of the library whose `src/lib.rs` holds the owner, imported as
/// `lib::Type` or `lib::*` through a library import name. Any other binding of
/// the name (a `use` from elsewhere, a rename to it, another glob, a local
/// item) or an unreadable example refuses.
fn example_imports_owner_type(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    type_name: &str,
) -> bool {
    let prefix = super::package_prefix(&owner.file).unwrap_or_default();
    let root = PathBuf::from(format!("{prefix}src/lib.rs"));
    if super::normalize_path(&owner.file) != super::normalize_path(&root)
        || !super::owner_impl_is_root_item_of(index, owner, &owner.file)
    {
        return false;
    }
    let Some(source) = index.doctest_source(test) else {
        return false;
    };
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let tree = parse.tree();
    let declares_type = tree.syntax().descendants().any(|node| {
        let name = ast::Struct::cast(node.clone())
            .and_then(|item| item.name())
            .or_else(|| ast::Enum::cast(node.clone()).and_then(|item| item.name()))
            .or_else(|| ast::Union::cast(node.clone()).and_then(|item| item.name()))
            .or_else(|| ast::TypeAlias::cast(node.clone()).and_then(|item| item.name()))
            .or_else(|| ast::Trait::cast(node.clone()).and_then(|item| item.name()))
            .or_else(|| ast::Module::cast(node.clone()).and_then(|item| item.name()))
            .or_else(|| ast::MacroRules::cast(node).and_then(|item| item.name()));
        name.is_some_and(|name| name.text().trim_start_matches("r#") == type_name)
    });
    if declares_type {
        return false;
    }
    let mut leaves = Vec::new();
    for item in tree.syntax().descendants().filter_map(ast::Use::cast) {
        let Some(use_tree) = item.use_tree() else {
            return false;
        };
        call_identity::expand_use_tree(&use_tree, &[], false, &mut leaves);
    }
    let library_names = index
        .member_crates
        .test_import_names(&test.file, &root, true);
    let syntax = owner_pin::OwnerPinSyntax::default();
    let mut bound = false;
    for (segments, renamed, external) in &leaves {
        let Some(last) = segments.last() else {
            return false;
        };
        let binds_name = last == "*"
            || renamed.as_deref() == Some(type_name)
            || (renamed.is_none() && last == type_name);
        if !binds_name {
            continue;
        }
        let owner_binding = match segments.as_slice() {
            [krate, leaf] => {
                !*external
                    && renamed.is_none()
                    && (leaf == type_name || leaf == "*")
                    && library_names.contains(krate)
                    && !owner_pin::test_crate_binds_root(test, krate, index, &syntax)
            }
            _ => false,
        };
        if !owner_binding {
            return false;
        }
        bound = true;
    }
    bound
}

#[cfg(test)]
mod tests;

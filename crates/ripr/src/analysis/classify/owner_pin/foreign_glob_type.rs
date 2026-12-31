//! #21579: a type name that a test gets from another crate's glob import.
//!
//! `use dial::prelude::*;` beside `Meter::new(5)` may mean the dependency's
//! own `Meter`, which no indexed file declares. The reading of a receiver
//! compares names, so such a test was credited to the workspace's `Meter`.
//!
//! The name is taken for the dependency's only when nothing the test's module
//! shows can bring in the workspace type: no declaration, no import of the
//! name, no macro call that may write one, and no glob of this crate, of a
//! module written here, or of a workspace library whose source is indexed.
//!
//! A private `Meter::new` has the same effect in an integration test: the call
//! can only be a trait's `new`, which may return anything. A file under
//! `tests/` that shares a crate root with the type's file (a unit test the
//! library mounts with `#[path]`, or a test that mounts the source) is no such
//! test.

use std::path::Path;

use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasName, HasVisibility};

use super::super::call_identity::under_tests_dir;
use super::super::transitive_reach::indexed_declaration;
use super::unseen_rebinding::{module_items, share_a_crate_root};
use super::{
    FunctionContainer, RustIndex, TestSummary, contains_as_whole_word, flattened_use_paths,
    mask_comments_and_strings, path_base_name, strip_raw,
};

/// What a module shows about where a type name comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    /// Something in reach may name the workspace's type.
    Workspace,
    /// The name is a module, so `Name::new(..)` is a call of its function.
    Module,
    /// Only globs of crates whose source is not read.
    ForeignGlobs,
    /// No glob either: another gate decides.
    Unread,
}

/// Whether the type `name`, spelled in `test`, can only be another crate's or
/// is a module.
pub(super) fn test_names_another_type(test: &TestSummary, name: &str, index: &RustIndex) -> bool {
    // An import in the body stands before those of the module.
    if contains_as_whole_word(&mask_comments_and_strings(&test.body), "use") {
        return false;
    }
    let syntax = &index.call_identity_memos.receiver_pin_syntax;
    let Some(source) = index.files().get(&test.file) else {
        return false;
    };
    let Some(scopes) = syntax.file_scopes(index, &test.file) else {
        return false;
    };
    let Some(scope) = scopes.scope_of_test(&source.data().source, test) else {
        return false;
    };
    matches!(
        name_source(&test.file, &scope.stack, name, index),
        Source::Module | Source::ForeignGlobs
    )
}

/// Whether the inherent `type_name::constructor` is not `pub` and `test` is an
/// integration test, which compiles as a crate of its own, without the file
/// that declares it.
pub(super) fn constructor_is_out_of_reach(
    type_name: &str,
    constructor: &str,
    test: &TestSummary,
    index: &RustIndex,
) -> bool {
    if !under_tests_dir(&test.file) {
        return false;
    }
    let functions = index.functions();
    let syntax = &index.call_identity_memos.receiver_pin_syntax;
    index
        .call_identity_memos
        .function_positions_named(index, constructor)
        .iter()
        .map(|&position| &functions[position])
        .filter(|function| {
            matches!(
                &function.item.container,
                FunctionContainer::Inherent { self_ty } if path_base_name(self_ty) == Some(type_name)
            )
        })
        .any(|function| {
            indexed_declaration(index, function).is_some_and(|declaration| {
                declaration
                    .visibility()
                    .is_none_or(|visibility| visibility.syntax().text() != "pub")
            }) && !share_a_crate_root(index, syntax, &test.file, &function.file)
        })
}

fn name_source(file: &Path, stack: &[String], name: &str, index: &RustIndex) -> Source {
    let items = module_items(index, file, stack);
    let is = |found: Option<ast::Name>, wanted: &str| {
        found.is_some_and(|found| strip_raw(found.text()) == wanted)
    };
    let mut globs = Vec::new();
    let mut imports = Vec::new();
    for item in &items {
        match item {
            ast::Item::Module(module) if is(module.name(), name) => return Source::Module,
            ast::Item::Struct(item) if is(item.name(), name) => return Source::Workspace,
            ast::Item::Enum(item) if is(item.name(), name) => return Source::Workspace,
            ast::Item::Union(item) if is(item.name(), name) => return Source::Workspace,
            ast::Item::TypeAlias(item) if is(item.name(), name) => return Source::Workspace,
            ast::Item::MacroCall(_) => return Source::Workspace,
            ast::Item::Use(item) => {
                for import in flattened_use_paths(&item.syntax().text().to_string()) {
                    let path = import.path.trim_start_matches("::").to_string();
                    if let Some(prefix) = path.strip_suffix("::*") {
                        globs.push(prefix.to_string());
                        continue;
                    }
                    let last = path.trim_end_matches("::self").rsplit("::").next();
                    let bound = import.alias.as_deref().or(last).unwrap_or_default();
                    imports.push(strip_raw(bound).to_string());
                }
            }
            ast::Item::ExternCrate(item) => imports.extend(
                item.rename()
                    .and_then(|rename| rename.name())
                    .map(|name| strip_raw(name.text()).to_string()),
            ),
            _ => {}
        }
    }
    if imports.iter().any(|import| import == name) {
        return Source::Workspace;
    }
    let mut answer = Source::Unread;
    for glob in &globs {
        // `use super::*;` shows what the module around this one shows.
        if glob == "super"
            && let Some((_, around)) = stack.split_last()
        {
            match name_source(file, around, name, index) {
                Source::Unread => {}
                Source::ForeignGlobs => answer = Source::ForeignGlobs,
                settled => return settled,
            }
            continue;
        }
        let first = strip_raw(glob.split("::").next().unwrap_or(glob));
        let written_here = matches!(first, "super" | "self" | "crate" | "$crate")
            || imports.iter().any(|import| import == first)
            || items
                .iter()
                .any(|item| matches!(item, ast::Item::Module(module) if is(module.name(), first)));
        if written_here || names_indexed_library(first, file, index) {
            return Source::Workspace;
        }
        answer = Source::ForeignGlobs;
    }
    answer
}

/// Whether `krate`, spelled in `file`, may be a workspace library whose crate
/// root is indexed. A workspace whose libraries are not known answers yes.
fn names_indexed_library(krate: &str, file: &Path, index: &RustIndex) -> bool {
    if matches!(krate, "std" | "core" | "alloc") {
        return false;
    }
    let Some(roots) = index.member_crates.library_root_files() else {
        return true;
    };
    roots
        .iter()
        .filter(|root| index.files().get(root).is_some())
        .any(|root| {
            index
                .member_crates
                .test_import_names(file, root, false)
                .iter()
                .any(|name| name == krate)
        })
}

//! #21301: a chain entry `Type::name(..)` whose type reaches the test by a
//! name the lexical type identity does not settle.
//!
//! [`spelled_assoc_call_binds_entry_type`] follows the test's own `use` path to
//! the type's declaration. It refuses every glob, so the usual unit test
//! (`mod tests { use super::*; }`) never entered a chain through an associated
//! function, and neither did a test that names the type through a re-export
//! (`use app::Type;` for `app::inner::Type`) or a type with parameters.
//!
//! Here the name itself is the identity, so it has to be the only one:
//!
//! - the workspace declares one `struct`, `enum`, `union` or `type` of the
//!   name, and no package left out of the index may declare it;
//! - the test spells the call as the plain path `Type::name(..)`, every call of
//!   the function's name on that line settles on the entry, and nothing in the
//!   test's scope hides the entry's type ([`impl_identity_is_shadowed`]);
//! - the test's file takes the type from the workspace: it declares it, or
//!   every import that binds the name starts at `crate`, `super`, `self`, a
//!   module the file declares or a workspace library, or, with no such import, a glob starts there and no
//!   glob starts at another crate. A type named like one of the prelude must
//!   be the file's own in every module that writes the name.
//!
//! The workspace can still hold another type of the name that no declaration
//! shows (`pub use a::NewType as Type;`, an `include!`d file, a macro), so a
//! link made here lends reach and never credit
//! ([`enters_chain_by_name_alone`]). Static evidence only.

use super::*;
use crate::analysis::classify::reveal::{UsePath, flattened_use_paths};

/// Whether `test` calls `entry`, an inherent associated function that is the
/// only one of its name on its type, as `Type::name(..)` through the one
/// workspace type of that name.
pub(super) fn test_calls_entry_by_type_name(
    test: &TestSummary,
    entry: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    // The `from_str` of a trait impl (#20723) is an entry by its path only.
    if !super::super::helper_transfer::LinkReading::follows_added_links()
        || !matches!(entry.item.container, FunctionContainer::Inherent { .. })
    {
        return false;
    }
    let Some(ty) = super::super::helper_transfer::impl_self_type(entry) else {
        return false;
    };
    let calls_entry = test.calls.iter().any(|call| {
        call.name == entry.name
            && (test.start_line..=test.end_line).contains(&call.line)
            && super::super::helper_transfer::call_spells_type_path(&call.text, &entry.name, &ty)
            && super::super::call_identity::text_calls_only_owner(index, entry, test, &call.text)
    }) && super::super::owner_pin::type_name_is_the_workspaces_one(
        &ty, &test.file, index,
    ) && index.files().get(&test.file).is_some_and(|facts| {
        // Every test of the file asks this, and it reads the whole file.
        index.call_identity_memos.memo_flag(
            format!("file_takes_type:{}:{ty}", test.file.display()),
            || file_takes_type_from_workspace(&facts.source, &ty, index),
        ) && !impl_identity_is_shadowed(test, entry, &ty, Some(&facts.source), index)
    });
    if calls_entry {
        super::super::helper_transfer::LinkReading::note_added_link();
    }
    calls_entry
}

/// Whether `test` enters `chain` by the type's name alone: an import, a
/// generated file or a macro may still give the name to another type, so such
/// a link shows that the test may run the owner and earns no credit.
pub(in crate::analysis) fn enters_chain_by_name_alone(
    test: &TestSummary,
    chain: &super::super::helper_transfer::HelperChain,
    index: &RustIndex,
) -> bool {
    let entries = || chain.hops.iter().map(|hop| &hop.caller);
    entries().any(|entry| test_calls_entry_by_type_name(test, entry, index))
        && !entries().any(|entry| {
            super::super::call_identity::assoc_entry_type_identity(index, entry).is_some_and(
                |identity| spelled_assoc_call_binds_entry_type(test, entry, &identity, index),
            )
        })
}

/// The standard types a file can name with no import.
const PRELUDE_TYPES: [&str; 5] = ["Box", "Option", "Result", "String", "Vec"];

/// Whether the bare name `ty` in a file with this `source` can only mean the
/// workspace's type of that name.
pub(in crate::analysis::classify) fn file_takes_type_from_workspace(
    source: &str,
    ty: &str,
    index: &RustIndex,
) -> bool {
    let starts_here = |import: &UsePath| {
        let path = import.path.trim_start_matches("::");
        let root = path.split("::").next().unwrap_or(path);
        matches!(root, "crate" | "super" | "self")
            || index.package_names.contains(root)
            || index.root_library_name.as_deref() == Some(root)
            || path == import.path && declares_module_at_root(source, root)
    };
    let imports = flattened_use_paths(source);
    let (globs, named): (Vec<&UsePath>, Vec<&UsePath>) = imports
        .iter()
        .partition(|import| import.path.ends_with("::*"));
    let binding: Vec<&UsePath> = named
        .into_iter()
        .filter(|import| match import.alias.as_deref() {
            Some(alias) => alias == ty,
            None => import.path.rsplit("::").next() == Some(ty),
        })
        .collect();
    if !binding.is_empty() {
        return binding
            .into_iter()
            .all(|import| import.alias.is_none() && starts_here(import))
            && (!PRELUDE_TYPES.contains(&ty) || every_module_sees_own_type(source, ty));
    }
    if PRELUDE_TYPES.contains(&ty) {
        return every_module_sees_own_type(source, ty);
    }
    let declared_here = || super::super::owner_pin::source_type_declaration_count(source, ty) == 1;
    declared_here()
        || globs.iter().any(|glob| starts_here(glob))
            && globs
                .iter()
                .all(|glob| starts_here(glob) || glob_of_standard_library(glob))
}

/// Whether every `use name::..;` of the file starts at its own `mod name`
/// (`mod part; pub use part::Type;`): both sit at the file's root, since a use
/// in an inner scope means a crate of the name, and no `cfg` may drop the module.
fn declares_module_at_root(source: &str, name: &str) -> bool {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasModuleItem, HasName},
    };
    crate::analysis::syntax::parse_clean_source_file(source).is_some_and(|parse| {
        let file = parse.tree();
        let spells = |import: &ast::Use| {
            let tree = import.use_tree().map(|tree| tree.syntax().text());
            tree.is_some_and(|text| super::super::contains_as_whole_word(&text.to_string(), name))
        };
        file.items().any(|item| match item {
            ast::Item::Module(module) => {
                module.name().is_some_and(|own| own.text() == name)
                    && !has_cfg_attribute(module.syntax())
            }
            _ => false,
        }) && file
            .syntax()
            .descendants()
            .filter_map(ast::Use::cast)
            .filter(spells)
            .all(|import| import.syntax().parent().as_ref() == Some(file.syntax()))
    })
}

/// Whether the prelude name `ty` means the workspace's type wherever the file
/// writes it. A module that neither declares nor imports it gets the standard
/// type, and nothing in the text of the call shows the difference. So the file
/// declares or imports the type at its root, and each inline module that writes the name
/// has `use super::*;`.
fn every_module_sees_own_type(source: &str, ty: &str) -> bool {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasModuleItem, HasName},
    };
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let file = parse.tree();
    let named = |name: Option<ast::Name>| name.is_some_and(|name| name.text() == ty);
    let imported = file
        .items()
        .filter(|item| matches!(item, ast::Item::Use(_)) && !has_cfg_attribute(item.syntax()))
        .flat_map(|item| flattened_use_paths(&item.syntax().text().to_string()))
        .filter(|import| import.alias.is_none() && import.path.rsplit("::").next() == Some(ty))
        .count();
    let declared = file
        .items()
        .filter(|item| match item {
            ast::Item::Struct(item) => named(item.name()),
            ast::Item::Enum(item) => named(item.name()),
            ast::Item::Union(item) => named(item.name()),
            _ => false,
        })
        .count();
    imported + declared == 1
        && super::super::owner_pin::source_type_declaration_count(source, ty) == declared
        && file
            .syntax()
            .descendants()
            .filter_map(ast::Module::cast)
            .filter_map(|module| module.item_list())
            .filter(|items| {
                super::super::contains_as_whole_word(&items.syntax().text().to_string(), ty)
            })
            .all(|items| {
                items.items().any(|item| match item {
                    ast::Item::Use(import) => import.use_tree().is_some_and(|tree| {
                        let text = tree.syntax().text().to_string();
                        text.split_whitespace().collect::<String>() == "super::*"
                    }),
                    _ => false,
                })
            })
}

/// `use std::fmt::*;` and the like: the standard library's globs outside its
/// prelude name types, but the one that also names a workspace type would make
/// the bare name ambiguous beside the workspace glob.
fn glob_of_standard_library(glob: &UsePath) -> bool {
    let path = glob.path.trim_start_matches("::");
    ["std::", "core::", "alloc::"]
        .iter()
        .any(|root| path.starts_with(root))
}

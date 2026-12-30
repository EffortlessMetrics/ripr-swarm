//! A value built by a test-side helper (RIPR-SPEC-0297, #5334):
//! `let version = version("1.2"); format!("{}", version)` where
//! `tests/util/mod.rs` holds `fn version(text: &str) -> Version`.
//!
//! Which `fn` a bare call means is decided by the module-helper reading
//! ([`module_helper::test_calls_module_helper`]); nothing here resolves
//! names on its own. This module only reads the helper's declared return type
//! and proves that the type it spells is the owner's. A same-file helper of
//! the test file is not read. Any doubt leaves the value untyped.

use super::super::{module_helper, package_prefix, path_is_absolute_form};
use crate::analysis::classify::helper_transfer;
use crate::analysis::facts::FunctionContainer;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasGenericParams, HasModuleItem, HasName},
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Facts about the helpers that hold for every test of one owner.
#[derive(Debug)]
pub(super) struct Candidates {
    /// Functions under a `tests/` directory whose declared return type spells
    /// the self type, by index position, with how they spell it.
    helpers: Vec<(usize, Spelling)>,
    owner_file: PathBuf,
    /// The owner package's `src/lib.rs`, only when it names the self type.
    library_root: Option<PathBuf>,
}

#[derive(Debug)]
enum Spelling {
    /// `-> T`, bound by the helper file's `use krate::T;`.
    Bare { krate: String },
    /// `-> krate::T`.
    Qualified { krate: String },
}

impl Spelling {
    fn krate(&self) -> &str {
        match self {
            Self::Bare { krate } | Self::Qualified { krate } => krate,
        }
    }
}

impl Candidates {
    pub(super) fn new(index: &RustIndex, owner: &FunctionSummary, self_type: &str) -> Self {
        let helpers: Vec<(usize, Spelling)> = index
            .functions()
            .iter()
            .enumerate()
            .filter(|(_, function)| {
                function.item.container == FunctionContainer::Free
                    && function
                        .file
                        .components()
                        .any(|part| part.as_os_str() == "tests")
            })
            .filter_map(|(at, function)| Some((at, returned(index, function, self_type)?)))
            .collect();
        let library_root = (!helpers.is_empty())
            .then(|| library_root_naming(index, owner, self_type))
            .flatten();
        Self {
            helpers,
            owner_file: owner.file.clone(),
            library_root,
        }
    }

    /// The helper names `test` may type a value of the self type with.
    pub(super) fn admitted_for<'i>(
        &self,
        index: &'i RustIndex,
        test: &TestSummary,
    ) -> Vec<&'i str> {
        let Some(library_root) = &self.library_root else {
            return Vec::new();
        };
        if path_is_absolute_form(&test.file)
            || package_prefix(&test.file) != package_prefix(&self.owner_file)
        {
            return Vec::new();
        }
        let functions = index.functions();
        self.helpers
            .iter()
            .filter_map(|(at, spelling)| Some((functions.get(*at)?, spelling)))
            .filter(|(helper, spelling)| {
                module_helper::direct_calls(test, helper).next().is_some()
                    && self.imports_the_owner_library(index, test, library_root, spelling.krate())
                    && module_helper::module_helper_is_in_scope(test, helper, index)
                    && !helper_transfer::entry_name_is_rivalled_or_imported(index, test, helper)
                    // Every call the test spells, also one inside a macro
                    // argument, must reach past local bindings to the helper.
                    // Read by scope, so `let version = version(..)` is the
                    // helper's call: that binding starts after it.
                    && !super::super::body_pattern_shadows_a_call(&test.body, &helper.name, None)
            })
            .map(|(helper, _)| helper.name.as_str())
            .collect()
    }

    /// `krate` is how the test's crate imports the owner's library, names no
    /// other package, and the test crate root does not rebind it.
    fn imports_the_owner_library(
        &self,
        index: &RustIndex,
        test: &TestSummary,
        library_root: &Path,
        krate: &str,
    ) -> bool {
        let names = BTreeSet::from([krate.to_string()]);
        index
            .member_crates
            .import_names(&test.file, library_root)
            .iter()
            .any(|name| name == krate)
            && index
                .member_crates
                .import_names_are_plain(&self.owner_file, &names)
            && index.files().get(&test.file).is_some_and(|facts| {
                !super::super::test_file_declares_item_named(&facts.source, krate)
            })
    }
}

/// How `function` spells the self type as its whole declared return type, when
/// it is a plain free `fn` of its file's top level and the spelling can only
/// name a type of the crate it is imported from.
fn returned(index: &RustIndex, function: &FunctionSummary, self_type: &str) -> Option<Spelling> {
    let facts = index.files().get(&function.file)?;
    let source: &str = &facts.source;
    // Cheap reading of the function's own text before any tree work: the
    // return type it must declare is written there.
    if !function.body.contains("->")
        || !function.body.contains(self_type)
        || source.contains(&format!("r#{self_type}"))
    {
        return None;
    }
    // The file's shared parse: one tree however many of its functions ask.
    let tree = index.source_syntax.get(index, &function.file)?.tree()?;
    let mut named = tree.items().filter_map(|item| match item {
        ast::Item::Fn(item) => item
            .name()
            .is_some_and(|name| name.text() == function.name.as_str())
            .then_some(item),
        _ => None,
    });
    let (Some(item), None) = (named.next(), named.next()) else {
        return None;
    };
    // Attributes are the module-helper reading's to judge.
    if item.generic_param_list().is_some()
        || item.where_clause().is_some()
        || item.async_token().is_some()
        || item.const_token().is_some()
        || item.unsafe_token().is_some()
        || item.abi().is_some()
    {
        return None;
    }
    let ast::Type::PathType(returned) = item.ret_type()?.ty()? else {
        return None;
    };
    let spelled: String = returned
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let spelling = if spelled == self_type {
        Spelling::Bare {
            krate: import_crate_of(&tree, source, self_type)?,
        }
    } else {
        let krate = spelled
            .strip_suffix(self_type)?
            .strip_suffix("::")?
            .trim_start_matches("::");
        if krate.is_empty()
            || !krate.bytes().all(super::super::is_ident_byte)
            || matches!(krate, "crate" | "self" | "super" | "Self")
        {
            return None;
        }
        Spelling::Qualified {
            krate: krate.to_string(),
        }
    };
    // The helper's file must not rebind the crate name, splice items, hold a
    // glob or declare another item named like the type.
    (!super::super::test_file_declares_item_named(source, self_type)
        && super::super::crate_name_unshadowed_in_file(
            index,
            &function.file,
            &function.body,
            spelling.krate(),
        ))
    .then_some(spelling)
}

/// The crate of the one `use krate::<name>;` that binds `name` in the file: a
/// top-level item without attributes or rename, and no other import of the
/// file binds `name`.
fn import_crate_of(tree: &ast::SourceFile, source: &str, name: &str) -> Option<String> {
    let binds = |import: &super::super::super::reveal::UsePath| {
        import.alias.as_deref() == Some(name) || import.path.rsplit("::").next() == Some(name)
    };
    let everywhere = super::super::super::reveal::flattened_use_paths(source)
        .iter()
        .filter(|import| binds(import))
        .count();
    let top_level: Vec<_> = tree
        .items()
        .filter_map(|item| match item {
            ast::Item::Use(item) if item.attrs().next().is_none() => Some(item),
            _ => None,
        })
        .flat_map(|item| {
            super::super::super::reveal::flattened_use_paths(&item.syntax().text().to_string())
        })
        .filter(|import| binds(import))
        .collect();
    let ([import], 1) = (top_level.as_slice(), everywhere) else {
        return None;
    };
    if import.alias.is_some() {
        return None;
    }
    let krate = import
        .path
        .strip_suffix(name)?
        .strip_suffix("::")?
        .trim_start_matches("::");
    (!krate.is_empty()
        && krate.bytes().all(super::super::is_ident_byte)
        && !matches!(krate, "crate" | "self" | "super"))
    .then(|| krate.to_string())
}

/// The owner package's `src/lib.rs` when `<library>::<name>` is the workspace's
/// declaration of `name`: the root declares it at top level, or re-exports it
/// unrenamed from the module that does. A root that re-exports a dependency's
/// type of the same name is refused.
fn library_root_naming(index: &RustIndex, owner: &FunctionSummary, name: &str) -> Option<PathBuf> {
    let library_root =
        super::super::super::owner_pin::target_root(&owner.file, index, &BTreeSet::new())?;
    let package = library_root.parent()?.parent()?;
    if library_root != package.join("src/lib.rs") {
        return None;
    }
    let source_dir = package.join("src");
    let declares = |source: &str| {
        crate::analysis::syntax::parse_clean_source_file(source).is_some_and(|parse| {
            parse.tree().items().any(|item| {
                // A `cfg`-gated declaration may not be the type the root
                // names in the test build.
                if item
                    .attrs()
                    .any(|attr| attr.syntax().text().to_string().contains("cfg"))
                {
                    return false;
                }
                let declared = match item {
                    ast::Item::Struct(item) => item.name(),
                    ast::Item::Enum(item) => item.name(),
                    ast::Item::Union(item) => item.name(),
                    _ => None,
                };
                declared.is_some_and(|declared| declared.text() == name)
            })
        })
    };
    let declaring: &Path = index
        .files()
        .iter()
        .find(|(file, facts)| {
            file.starts_with(&source_dir) && facts.source.contains(name) && declares(&facts.source)
        })?
        .0;
    let root = index.files().get(&library_root)?;
    super::super::library_root_names_type_of_file(index, &root.source, declaring, package, name)
        .then_some(library_root)
}

//! A test file a built `tests/` target loads through a literal `#[path]`
//! module (#19210).
//!
//! The call-identity rule places a `tests/` file by where it sits: a
//! `#[path]` in a `tests/` file may move any module, so a package with one
//! leaves every `tests/` helper without a placed identity, and a call of
//! such a helper reads as an unresolved owner identity (`infection_unknown`)
//! even when the helper and its caller share one file. A same-file call of a
//! free function needs no placement: the file's own scopes decide it
//! ([`super::OwnerCallIdentity::same_file_helper`]).
//!
//! The reading is folded into [`super::qualified_owner_calls_resolve`], the
//! one predicate every consumer (input rows, chain edges, the unresolved
//! identity decline) asks, so no consumer reads it alone.
//!
//! That lexical reading credits a test only when the file is built, so it is
//! granted only to a file this module proves is loaded by a built target:
//!
//! - the chain from the file to its root is made of resolved module edges the
//!   index holds, each the file's only parent (a file loaded twice, or one an
//!   `include!` reaches, is refused);
//! - every edge is an item-level `mod` of the parent's source that carries no
//!   `cfg`/`cfg_attr` and, with `#[path]`, names the child with a literal path
//!   without a `..` segment (a loader inside an inline module, a function
//!   body or a macro, a `cfg`-gated item and a computed path are refused);
//! - no file of the chain is gated by an inner `#![cfg(..)]`;
//! - the root is a `tests/<name>.rs` target Cargo discovers and runs
//!   ([`crate::analysis::facts::member_crates::MemberCrates::is_plainly_built_test_root`]),
//!   not one an explicit `[[test]]` table replaces or shadows, and the file
//!   sits below the root's `tests/` directory;
//! - every file of the chain is a real file, not a symbolic link;
//! - nothing in the workspace may add an unmodeled load: no include
//!   limitation, lexical fallback, unresolved `#[path]` or item-position
//!   macro in the file's package.
//!
//! A file declared with plain `mod` in a package whose other `tests/` file
//! uses `#[path]` passes the same proof, so it reads as it would in a package
//! without any `#[path]`; the remap no longer costs it its helper reading.
//!
//! An `include!`d fragment is never granted this reading: its scopes are its
//! includer's, which the same-file lexical identity does not model.
//!
//! Any doubt keeps the layout reading, which never grants new credit.

use super::{RustIndex, package_key_in, under_tests_dir};
use crate::analysis::facts::{ModulePathTarget, SourceRoleProvenanceEdgeKind};
use crate::analysis::syntax::{rust_module_tree_scan, rust_unconditional_top_level_loads};
use std::path::{Path, PathBuf};

/// Chain-length bound: the root, up to three loader files, and the file
/// (four module edges).
const MAX_CHAIN_EDGES: usize = 4;

/// Whether a built `tests/<name>.rs` target loads `file` through a chain of
/// unconditional default or literal-`#[path]` `mod` edges (see the module
/// documentation). `false` on any doubt.
pub(super) fn file_loaded_by_built_test_target(index: &RustIndex, file: &Path) -> bool {
    *index
        .call_identity_memos
        .loaded_test_files
        .get_or_build(&file.to_path_buf(), || read_loaded_test_file(index, file))
}

fn read_loaded_test_file(index: &RustIndex, file: &Path) -> bool {
    if super::super::related_tests::path_is_absolute_form(file)
        || file.extension().is_none_or(|extension| extension != "rs")
        || !under_tests_dir(file)
        || !package_composition_is_settled(index, file)
    {
        return false;
    }
    let mut current = file.to_path_buf();
    for _ in 0..=MAX_CHAIN_EDGES {
        if !file_is_real_and_ungated(index, &current) {
            return false;
        }
        match parent_edge(index, &current) {
            ParentEdge::Root => {
                // The file sits below the root's own `tests/` directory, not
                // beside it (a `tests/<name>.rs` is a root of its own).
                return current != file
                    && file.starts_with(current.parent().unwrap_or(Path::new("")))
                    && file.parent() != current.parent()
                    && index.member_crates.is_plainly_built_test_root(&current);
            }
            ParentEdge::Doubt => return false,
            ParentEdge::Loaded(parent) => {
                if !parent_loads_unconditionally(index, &parent, &current) {
                    return false;
                }
                current = parent;
            }
        }
    }
    false
}

enum ParentEdge {
    /// No file loads it: a crate root.
    Root,
    /// The one resolved module parent.
    Loaded(PathBuf),
    /// Several parents, an include, an unresolved relation or an unsupported
    /// edge.
    Doubt,
}

fn parent_edge(index: &RustIndex, file: &Path) -> ParentEdge {
    let Some(facts) = index.files().get(file) else {
        return ParentEdge::Doubt;
    };
    if facts.used_lexical_fallback || facts.role_provenance.earliest_unresolved_reason.is_some() {
        return ParentEdge::Doubt;
    }
    let Some(module_parents) = index.execution_module_parents.as_ref() else {
        return ParentEdge::Doubt;
    };
    let module_edges = module_parents
        .get(file)
        .map(Vec::as_slice)
        .unwrap_or_default();
    // A fragment `include!` pastes into this file, or this file pastes into
    // another, is a composition this reading does not model.
    if index.include_parents.contains_key(file)
        || index.include_targets.contains(file)
        || facts
            .role_provenance
            .edges
            .iter()
            .any(|edge| edge.kind != SourceRoleProvenanceEdgeKind::Module)
    {
        return ParentEdge::Doubt;
    }
    let mut non_block_module_edges = module_edges
        .iter()
        .filter(|edge| edge.kind == SourceRoleProvenanceEdgeKind::Module && !edge.block_level);
    match non_block_module_edges.next() {
        Some(edge) if non_block_module_edges.next().is_none() => {
            ParentEdge::Loaded(edge.parent.clone())
        }
        Some(_) => ParentEdge::Doubt,
        None => {
            let has_module_edge = module_edges
                .iter()
                .any(|edge| edge.kind == SourceRoleProvenanceEdgeKind::Module);
            if !has_module_edge && facts.role_provenance.edges.is_empty() {
                ParentEdge::Root
            } else {
                ParentEdge::Doubt
            }
        }
    }
}

/// Whether `parent`'s source declares `child` at item level with no `cfg`,
/// and exactly one such declaration names it: a `mod name;` whose name is the
/// child's file stem (`name/mod.rs` reads as its directory) when no `#[path]`
/// of the parent, gated or not, lands on the child, or a literal `#[path]`
/// that resolves below the parent's directory to the child.
fn parent_loads_unconditionally(index: &RustIndex, parent: &Path, child: &Path) -> bool {
    let Some(parent_facts) = index.files().get(parent) else {
        return false;
    };
    let Some(loads) = rust_unconditional_top_level_loads(&parent_facts.source) else {
        return false;
    };
    if loads.file_gated {
        return false;
    }
    let directory = parent.parent().unwrap_or(Path::new(""));
    let child_text = super::super::related_tests::normalize_path(child);
    let stem = child.file_stem().and_then(|stem| stem.to_str());
    let child_module_name = if stem == Some("mod") {
        child
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
    } else {
        stem
    };
    // A `#[path]` declaration of the parent that lands on the child, gated
    // or not, is where the child's edge may come from; a same-named default
    // `mod` then loads another file and vouches for nothing. The literal is
    // resolved the way the module edges resolve it, and one that cannot be
    // resolved may land anywhere.
    let path_declares_child =
        parent_facts
            .module_declarations
            .iter()
            .any(|declaration| match &declaration.path_target {
                ModulePathTarget::Literal(literal) => {
                    crate::analysis::facts::resolve_relative_module_path(directory, literal)
                        .is_none_or(|target| {
                            super::super::related_tests::normalize_path(&target) == child_text
                        })
                }
                ModulePathTarget::Default | ModulePathTarget::Unknown => false,
            });
    // A default `mod name;` of a top-level item lands beside the parent (a
    // root, `mod.rs` or `#[path]` file) or in the parent's own directory;
    // a child anywhere else came through another edge (an inline module).
    let parent_stem = parent.file_stem().map(|stem| directory.join(stem));
    let default_lands_on_child = |name: &str| {
        let mut homes = vec![directory.to_path_buf()];
        homes.extend(parent_stem.clone());
        homes.iter().any(|home| {
            [
                home.join(format!("{name}.rs")),
                home.join(name).join("mod.rs"),
            ]
            .iter()
            .any(|candidate| super::super::related_tests::normalize_path(candidate) == child_text)
        })
    };
    let mut loaders = parent_facts
        .module_declarations
        .iter()
        .filter(|declaration| {
            matches!(&declaration.path_target, ModulePathTarget::Literal(literal) if {
                crate::analysis::facts::resolve_relative_module_path(directory, literal)
                    .is_some_and(|target| {
                        super::super::related_tests::normalize_path(&target) == child_text
                    })
            })
        });
    let block_only_path = match loaders.next() {
        Some(first) => first.block_level && loaders.all(|declaration| declaration.block_level),
        None => false,
    };
    let named = loads
        .loads
        .iter()
        .filter(|load| match &load.path {
            None => {
                !path_declares_child
                    && Some(load.name.as_str()) == child_module_name
                    && default_lands_on_child(&load.name)
            }
            Some(literal) => {
                !literal.is_absolute()
                    && literal
                        .components()
                        .all(|part| matches!(part, std::path::Component::Normal(_)))
                    && super::super::related_tests::normalize_path(&directory.join(literal))
                        == child_text
            }
        })
        .count();
    named == 1 && !block_only_path
}

/// The file is a real file (no symbolic link on its path) and its own inner
/// attributes carry no `cfg`.
fn file_is_real_and_ungated(index: &RustIndex, file: &Path) -> bool {
    index.member_crates.path_has_no_symlink(file)
        && index.files().get(file).is_some_and(|facts| {
            rust_unconditional_top_level_loads(&facts.source).is_some_and(|loads| !loads.file_gated)
        })
}

/// Whether the composition of `file`'s package and workspace is fully
/// modeled: no include limitation, no file read lexically, no unresolved
/// `#[path]` anywhere, and no item-position macro that could expand to a
/// load in the package.
fn package_composition_is_settled(index: &RustIndex, file: &Path) -> bool {
    if !index.include_limitations.is_empty() {
        return false;
    }
    let package = package_key_in(index, file);
    *index
        .call_identity_memos
        .settled_packages
        .get_or_build(&package, || read_package_composition(index, &package))
}

/// [`package_composition_is_settled`] for `package`: one pass over the
/// index, shared by every test file of the package.
fn read_package_composition(index: &RustIndex, package: &Option<String>) -> bool {
    index.files().iter().all(|(path, facts)| {
        !facts.used_lexical_fallback
            && facts
                .module_declarations
                .iter()
                .all(|declaration| declaration.path_target != ModulePathTarget::Unknown)
            && (package_key_in(index, path) != *package
                || rust_module_tree_scan(&facts.source).items_complete)
    })
}

/// Whether every call of the free function `helper` in `call_text`, made by
/// `test` of the same file, is settled on `helper` by the file's own scopes,
/// for a file a built target loads ([`file_loaded_by_built_test_target`]).
/// The layout placement the rest of this module's family needs is not
/// required: both sides sit in one file, so the same-file lexical identity
/// ([`super::OwnerCallIdentity::same_file_helper`]) decides, with the
/// shadowing refusals every other same-file helper admission applies.
pub(in crate::analysis) fn loaded_test_helper_call_resolves(
    index: &RustIndex,
    helper: &super::FunctionSummary,
    test: &super::TestSummary,
    call_text: &str,
) -> bool {
    if helper.item.container != super::FunctionContainer::Free
        || helper.file != test.file
        || !file_loaded_by_built_test_target(index, &helper.file)
    {
        return false;
    }
    let qualifiers = super::call_qualifiers(call_text, &helper.name);
    !qualifiers.is_empty()
        && qualifiers.iter().all(|qualifier| {
            let Some(segments) = qualifier else {
                return false;
            };
            // `super` and `crate` name modules by the loader's module tree,
            // which the file's physical location does not show; only paths
            // that stay inside the file are read here.
            if segments
                .iter()
                .any(|segment| matches!(segment.as_str(), "super" | "crate"))
            {
                return false;
            }
            let prefix = (!segments.is_empty()).then(|| segments.join("::"));
            super::super::owner_pin::same_file_free_helper_call_reaches_owner(
                test,
                helper,
                prefix.as_deref(),
                index,
                &index.call_identity_memos.receiver_pin_syntax,
            )
        })
}

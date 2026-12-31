//! #23184: what `#[macro_use] extern crate NAME;` of a package in this
//! repository may bring in.
//!
//! The import takes every macro in the root of the crate, so it replaces a
//! standard assertion only when that root holds a macro of the same name. A
//! macro gets there by `#[macro_export]`, by a public `use` or glob, or by an
//! expansion that writes one of those. ripr reads the package's own files for
//! all three; a run on the importing package alone does not index them.

use super::super::call_identity::has_path_attribute;
use super::unseen_member::sources_below;
use super::{MacroBindingKind, RustIndex, assertion_context_macros};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::syntax::{parse_clean_source_file, trusted_macro_binding_sites};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasName, HasVisibility},
};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

/// [`macro_use_names`], read once per index.
pub(super) fn names_from(index: &RustIndex, library: &Path) -> Option<Arc<BTreeSet<String>>> {
    let memo = &index.call_identity_memos.macro_use_names;
    if let Some(known) = memo.borrow().get(library) {
        return known.clone();
    }
    let names = macro_use_names(library).map(Arc::new);
    memo.borrow_mut()
        .insert(library.to_path_buf(), names.clone());
    names
}

/// The audited macro names the library in `library_directory` may hand to a `#[macro_use] extern crate`, or `None` when its files leave that
/// open.
fn macro_use_names(library_directory: &Path) -> Option<BTreeSet<String>> {
    names_of(&sources_below(library_directory)?)
}

fn names_of(sources: &[String]) -> Option<BTreeSet<String>> {
    let names = assertion_context_macros();
    let mut modules = BTreeSet::new();
    let mut globs = Vec::new();
    let mut exported = BTreeSet::new();
    for source in sources {
        // A `#[path]` may load a file of another directory.
        if has_path_attribute(source) || is_proc_macro_source(source) {
            return None;
        }
        // Every `mod name;` of the package is one of the files read here.
        for (name, site) in
            trusted_macro_binding_sites(source, &BTreeSet::new(), &names, &|_, _| true, &|_| false)
        {
            let stays_inside = match site.kind {
                MacroBindingKind::Definition
                | MacroBindingKind::Import
                | MacroBindingKind::UnverifiedDropIn(_)
                | MacroBindingKind::ForeignGlob(_) => site.crate_local,
                // What this crate imports the same way is not in its root.
                MacroBindingKind::MacroUse(_) | MacroBindingKind::ExternMacroUse { .. } => true,
                MacroBindingKind::Unparsed | MacroBindingKind::Included => return None,
                _ => false,
            };
            if !stays_inside {
                exported.insert(name);
            }
        }
        let parse = parse_clean_source_file(source)?;
        for node in parse.tree().syntax().descendants() {
            if let Some(module) = ast::Module::cast(node.clone()) {
                modules.extend(module.name().map(|name| name.text().to_string()));
            } else if let Some(item) = ast::Enum::cast(node.clone()) {
                modules.extend(item.name().map(|name| name.text().to_string()));
            } else if let Some(import) = ast::Use::cast(node.clone()) {
                if import
                    .visibility()
                    .is_some_and(|visible| visible.syntax().text() == "pub")
                {
                    globs.extend(glob_segments(&import));
                }
            } else if ast::TokenTree::can_cast(node.kind()) && writes_public_glob(&node.to_string())
            {
                return None;
            }
        }
    }
    // A public glob of another crate may hand on a macro of any name.
    globs
        .iter()
        .all(|glob| stays_in_crate(glob, &modules))
        .then_some(exported)
}

/// Whether `source` exports a procedural macro, which no `macro_rules!` shows.
fn is_proc_macro_source(source: &str) -> bool {
    let compact: String = mask_comments_and_strings(source)
        .split_whitespace()
        .collect();
    compact.contains("#[proc_macro")
}

/// The path of every `*` in `import`, one string a segment.
fn glob_segments(import: &ast::Use) -> Vec<Vec<String>> {
    import
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|tree| tree.star_token().is_some())
        .map(|star| {
            let mut paths: Vec<String> = star
                .syntax()
                .ancestors()
                .filter_map(ast::UseTree::cast)
                .filter_map(|tree| tree.path())
                .map(|path| path.syntax().text().to_string())
                .collect();
            paths.reverse();
            paths
                .join("::")
                .split("::")
                .map(|segment| segment.trim().to_string())
                .collect()
        })
        .collect()
}

/// Whether a glob path names only the standard crates or modules and enums
/// that this package declares.
fn stays_in_crate(glob: &[String], modules: &BTreeSet<String>) -> bool {
    match glob.first().map(String::as_str) {
        Some("std" | "core" | "alloc") => !modules.contains(&glob[0]),
        Some(_) => glob.iter().all(|segment| {
            matches!(segment.as_str(), "crate" | "self" | "super") || modules.contains(segment)
        }),
        None => false,
    }
}

/// Whether macro tokens spell a `pub use` and a `*` after it.
fn writes_public_glob(tokens: &str) -> bool {
    let masked = mask_comments_and_strings(tokens);
    let compact: String = masked.split_whitespace().collect();
    compact
        .find("pubuse")
        .is_some_and(|at| compact[at..].contains('*'))
}

#[cfg(test)]
mod tests;

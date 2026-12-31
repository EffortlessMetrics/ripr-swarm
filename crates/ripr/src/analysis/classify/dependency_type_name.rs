//! Whether a package's own code writes a type name that a workspace
//! dependency may supply (#23404).
//!
//! `b` depends on `a` and both declare a `Cap`. As long as no file of `b`
//! imports `Cap` through a dependency, by name or by a glob, and none spells
//! `a::Cap`, every `Cap` in `b` is `b`'s own, and `b`'s tests read as they do
//! when `a` is not indexed. The reading is of names only and errs toward
//! "may supply": one glob from a dependency is enough.

use super::owner_pin::{target_root, whole_word_offsets};
use super::reveal::flattened_use_paths;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionImplContext, FunctionSummary};
use crate::analysis::rust_index::RustIndex;
use std::collections::BTreeSet;
use std::path::Path;

/// Whether a file of the package of `method`, the files `inside` holds for,
/// may mean by the name of the method's type an item of a dependency.
/// `dependencies` are the names its manifest gives its path dependencies.
pub(in crate::analysis) fn owner_type_name_may_come_from_a_dependency(
    index: &RustIndex,
    method: &FunctionSummary,
    inside: impl Fn(&Path) -> bool,
    dependencies: &BTreeSet<String>,
) -> bool {
    let FunctionImplContext::Impl { self_type } = &method.impl_context else {
        return true;
    };
    let files: Vec<_> = index
        .files()
        .iter()
        .filter(|(file, _)| inside(file))
        .collect();
    let own: BTreeSet<String> = target_root(&method.file, index, &BTreeSet::new())
        .map(|root| {
            files
                .iter()
                .flat_map(|(file, _)| index.member_crates.import_names(file, &root))
                .collect()
        })
        .unwrap_or_default();
    // A dependency's `[lib] name` is not in the manifest that names the
    // dependency, so every member's library counts.
    let mut outside: BTreeSet<String> = index
        .workspace_member_crates()
        .iter()
        .map(|name| name.replace('-', "_"))
        .filter(|name| !own.contains(name))
        .chain(dependencies.iter().cloned())
        .collect();
    let sources: Vec<&str> = files
        .iter()
        .map(|(_, facts)| facts.source.as_ref())
        .collect();
    sources_may_name(self_type, &sources, &mut outside)
}

/// Whether one of `sources` names `ty` through a path with a segment in
/// `outside`. Names such paths bind (`use a::parts;`, `use a as base;`) join
/// `outside`, for a later `parts::Cap`.
fn sources_may_name(ty: &str, sources: &[&str], outside: &mut BTreeSet<String>) -> bool {
    let mut imports = Vec::new();
    for source in sources {
        for import in flattened_use_paths(source) {
            imports.push((segments(&import.path), import.alias));
        }
        let masked = mask_comments_and_strings(source);
        for at in whole_word_offsets(&masked, "crate") {
            let mut words = masked[at + "crate".len()..].split_whitespace();
            if masked[..at].trim_end().ends_with("extern")
                && let (Some(name), Some("as"), Some(alias)) =
                    (words.next(), words.next(), words.next())
            {
                imports.push((
                    segments(name),
                    Some(alias.trim_end_matches(';').to_string()),
                ));
            }
        }
    }
    loop {
        let known = outside.len();
        for (path, alias) in &imports {
            if !path.iter().any(|segment| outside.contains(segment)) {
                continue;
            }
            let last = path.last().map(String::as_str).unwrap_or_default();
            // `use a::parts::{self}` binds `parts`.
            let last = match last {
                "self" => path.iter().rev().nth(1).map_or("", String::as_str),
                last => last,
            };
            let bound = alias
                .as_deref()
                .map_or(last, |alias| alias.strip_prefix("r#").unwrap_or(alias));
            if bound == "*" || bound == ty || last == ty {
                return true;
            }
            outside.insert(bound.to_string());
        }
        if outside.len() == known {
            break;
        }
    }
    sources.iter().any(|source| {
        let masked = mask_comments_and_strings(source);
        whole_word_offsets(&masked, ty).into_iter().any(|at| {
            let mut before = masked[..at].trim_end();
            let mut qualified = false;
            while let Some(path) = before.strip_suffix("::") {
                qualified = true;
                let path = path.trim_end();
                let start = path
                    .char_indices()
                    .rev()
                    .take_while(|(_, ch)| crate::analysis::is_name_letter(*ch) || *ch == '_')
                    .last()
                    .map_or(path.len(), |(start, _)| start);
                // `<T>::Cap`, `$crate::Cap` and a leading `::` name no
                // dependency in `outside`.
                if start == path.len() {
                    return path.ends_with('>');
                }
                if outside.contains(&path[start..]) {
                    return true;
                }
                before = path[..start].trim_end();
                before = before.strip_suffix("r#").unwrap_or(before);
            }
            qualified && before.ends_with('$')
        })
    })
}

fn segments(path: &str) -> Vec<String> {
    path.split("::")
        .map(|segment| segment.trim().trim_start_matches("r#").to_string())
        .filter(|segment| !segment.is_empty())
        .collect()
}

//! #21838: the module path of a file a plain `#[path = "file.rs"]` moves.
//!
//! A file's place under `src/` names its module path. One `#[path]` breaks
//! that for the file it names and for whatever sits at the module's default
//! place, and for nothing else. When every `#[path]` of a package is a plain
//! literal on a top-level `mod name;` that settles on one indexed file, the
//! moved files take the path their declaration gives them and every other
//! file keeps its own. Anything less certain answers `None`, which leaves
//! the package's module paths unread, as before.

use super::super::owner_pin::lexical_file_module_count;
use super::super::related_tests::normalize_path;
use super::{
    RustIndex, custom_lib_root_placement, file_module_segments, has_path_attribute, package_key,
    path_attributes_stay_in_test_dir, src_body,
};
use crate::analysis::extract::mask_comments_and_strings;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One `#[path = "target"] mod name;` of a file.
pub(super) struct ModuleMove {
    name: String,
    target: PathBuf,
}

/// Every move `source` declares, or `None` when one of its `#[path]`s is not
/// a plain literal below the file's directory on a top-level `mod name;`
/// whose name the file spells in no other `mod`.
pub(super) fn module_moves(file: &Path, source: &str) -> Option<Vec<ModuleMove>> {
    use ra_ap_syntax::ast::{self, HasAttrs, HasModuleItem, HasName};
    // Every `#[path]` is then a bare literal attribute of some module.
    if !path_attributes_stay_in_test_dir(source) {
        return None;
    }
    let directory = file.parent()?;
    let masked = mask_comments_and_strings(source);
    let parse = crate::analysis::syntax::parse_clean_source_file(source)?;
    let mut moves = Vec::new();
    for item in parse.tree().items() {
        let ast::Item::Module(module) = item else {
            continue;
        };
        let mut literals = module.attrs().filter_map(|attr| {
            let compact: String = attr.to_string().split_whitespace().collect();
            compact
                .strip_prefix("#[path=\"")?
                .strip_suffix("\"]")
                .map(str::to_string)
        });
        let Some(literal) = literals.next() else {
            continue;
        };
        let name = module.name()?.text().trim_start_matches("r#").to_string();
        if literals.next().is_some()
            || module.item_list().is_some()
            || module_spellings(&masked, &name) != 1
        {
            return None;
        }
        moves.push(ModuleMove {
            name,
            target: directory.join(literal),
        });
    }
    // A `#[path]` on a nested module is not among the top-level ones.
    let compact: String = masked.split_whitespace().collect();
    (compact.matches("#[path=").count() == moves.len()).then_some(moves)
}

/// How often `masked` spells `mod name`, with a body or without one.
fn module_spellings(masked: &str, name: &str) -> usize {
    let words: Vec<&str> = masked
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty() && *word != "r")
        .collect();
    words
        .windows(2)
        .filter(|pair| *pair == ["mod", name])
        .count()
}

/// The module segments of every file the moves of `package` place, keyed by
/// normalized path, or `None` when one of them does not settle.
pub(super) fn moved_module_segments(
    index: &RustIndex,
    package: Option<&str>,
    declared: &[(PathBuf, Option<Vec<ModuleMove>>)],
) -> Option<BTreeMap<String, Vec<String>>> {
    // The package's `src/` files, by path and by the module their place names.
    let mut sources: BTreeMap<String, &str> = BTreeMap::new();
    let mut by_place: BTreeMap<Vec<String>, Vec<String>> = BTreeMap::new();
    for (path, facts) in index.files().iter() {
        let normalized = normalize_path(path);
        if src_body(&normalized).is_none() || package_key(path).as_deref() != package {
            continue;
        }
        if let Some(place) = file_module_segments(path) {
            by_place.entry(place).or_default().push(normalized.clone());
        }
        sources.insert(normalized, facts.data().source.as_ref());
    }
    let mut placed = BTreeMap::new();
    for (file, moves) in declared {
        let parent = plain_source_segments(index, file, package)?;
        for ModuleMove { name, target } in moves.as_ref()? {
            let layout = plain_source_segments(index, target, package)?;
            let key = normalize_path(target);
            let source = sources.get(&key)?;
            // Its own out-of-line modules would sit beside it.
            if layout.is_empty()
                || lexical_file_module_count(source) > 0
                || has_path_attribute(source)
            {
                return None;
            }
            // A file its default parent also declares is two modules.
            let (stem, above) = layout.split_last()?;
            let declared_in_place = !(above == parent && stem == name)
                && by_place.get(above).into_iter().flatten().any(|path| {
                    sources.get(path).is_some_and(|source| {
                        module_spellings(&mask_comments_and_strings(source), stem) > 0
                    })
                });
            let mut segments = parent.clone();
            segments.push(name.clone());
            // A file at the module's default place is compiled by nothing
            // here, yet its place spells the moved module's path.
            let default_taken = by_place
                .range(segments.clone()..)
                .take_while(|(place, _)| place.starts_with(&segments))
                .flat_map(|(_, paths)| paths)
                .any(|path| *path != key);
            if declared_in_place || default_taken || placed.insert(key, segments).is_some() {
                return None;
            }
        }
    }
    // A moved file that moves others would need its own path first.
    declared
        .iter()
        .all(|(file, _)| !placed.contains_key(&normalize_path(file)))
        .then_some(placed)
}

/// The layout segments of a `src/` file of `package` that is no binary
/// target's and not below a custom library root.
fn plain_source_segments(
    index: &RustIndex,
    file: &Path,
    package: Option<&str>,
) -> Option<Vec<String>> {
    let normalized = normalize_path(file);
    let body = src_body(&normalized)?;
    (!body.starts_with("bin/")
        && package_key(file).as_deref() == package
        && custom_lib_root_placement(index, file).is_none())
    .then(|| file_module_segments(file))
    .flatten()
}

#[cfg(test)]
mod tests;

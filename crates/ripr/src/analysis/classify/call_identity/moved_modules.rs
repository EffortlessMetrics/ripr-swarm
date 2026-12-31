//! #21838: the module path of a file a plain `#[path = "file.rs"]` moves.
//!
//! A file's place under `src/` names its module path. One `#[path]` breaks
//! that for the file it names and for whatever sits at the module's default
//! place, and for nothing else. When every `#[path]` of a package is a plain
//! literal on a top-level `mod name;` that settles on one indexed file, the
//! moved files take the path their declaration gives them and every other
//! file keeps its own. Anything less certain answers `None`, which leaves
//! the package's module paths unread, as before.

use super::super::owner_pin::{lexical_file_module_count, whole_word_offsets};
use super::super::related_tests::normalize_path;
use super::{
    RustIndex, custom_lib_root_placement, file_module_segments, has_path_attribute, package_key,
    path_attribute_literal, path_attributes_climb_at_most, src_body,
};
use crate::analysis::extract::mask_comments_and_strings;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One `#[path = "target"] mod name;` of a file.
pub(super) struct ModuleMove {
    name: String,
    target: PathBuf,
}

/// Every move `source` declares, or `None` when one of its `#[path]`s is not
/// a plain literal below the file's directory on a top-level `mod name;`
/// whose name the file spells in no other `mod`. Several such declarations of
/// one name choose a file by platform (#23238).
pub(super) fn module_moves(file: &Path, source: &str) -> Option<Vec<ModuleMove>> {
    use ra_ap_syntax::ast::{self, HasAttrs, HasModuleItem, HasName};
    // Every `#[path]` is then a bare literal attribute of some module.
    if !path_attributes_climb_at_most(source, 0) {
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
        let mut literals = module
            .attrs()
            .filter_map(|attr| path_attribute_literal(&attr));
        let Some(literal) = literals.next() else {
            continue;
        };
        let name = module.name()?.text().trim_start_matches("r#").to_string();
        if literals.next().is_some() || module.item_list().is_some() {
            return None;
        }
        moves.push(ModuleMove {
            name,
            target: directory.join(literal),
        });
    }
    if moves.iter().any(|one| {
        let declared = moves.iter().filter(|other| other.name == one.name).count();
        module_spellings(&masked, &one.name) != declared
    }) {
        return None;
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

/// Whether a `mod name` of `masked` may load a file: any spelling but an
/// inline body that spells no `mod` itself.
fn may_load_module(masked: &str, name: &str) -> bool {
    let inline = whole_word_offsets(masked, "mod")
        .into_iter()
        .filter(|offset| {
            masked[offset + "mod".len()..]
                .trim_start()
                .strip_prefix(name)
                .and_then(|rest| rest.trim_start().strip_prefix('{'))
                .and_then(|rest| rest.get(..block_length(rest)?))
                .is_some_and(|body| whole_word_offsets(body, "mod").is_empty())
        })
        .count();
    module_spellings(masked, name) > inline
}

/// The length of the block body `masked` starts inside of.
fn block_length(masked: &str) -> Option<usize> {
    let mut depth = 1_usize;
    masked
        .char_indices()
        .find(|(_, ch)| {
            match ch {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            depth == 0
        })
        .map(|(at, _)| at)
}

/// The files the moves of a package place, by normalized path.
pub(super) struct MovedFiles {
    /// The module segments each one takes.
    pub(super) segments: BTreeMap<String, Vec<String>>,
    /// Those that share their module path with another one (#23238). A call
    /// names a function of each the same way.
    pub(super) alternatives: BTreeSet<String>,
}

/// Where the moves of `package` place its files, or `None` when one of them
/// does not settle.
pub(super) fn moved_module_segments(
    index: &RustIndex,
    package: Option<&str>,
    declared: &[(PathBuf, Option<Vec<ModuleMove>>)],
) -> Option<MovedFiles> {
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
    let mut alternatives = BTreeSet::new();
    let mut taken = Vec::new();
    for (file, moves) in declared {
        let parent = plain_source_segments(index, file, package)?;
        let moves = moves.as_ref()?;
        for ModuleMove { name, target } in moves {
            let shares_path = moves.iter().filter(|other| other.name == *name).count() > 1;
            let layout = plain_source_segments(index, target, package)?;
            let key = normalize_path(target);
            let source = sources.get(&key)?;
            if layout.is_empty() || has_path_attribute(source) {
                return None;
            }
            // Its own out-of-line modules sit beside it. Beside a `mod.rs`
            // that is the folder its place owns, which moves whole (#23212).
            let folder = lexical_file_module_count(source) > 0;
            if folder && target.file_name().is_none_or(|file| file != "mod.rs") {
                return None;
            }
            // A file its default parent also declares is two modules.
            let (stem, above) = layout.split_last()?;
            let declared_in_place = !(above == parent && stem == name)
                && by_place.get(above).into_iter().flatten().any(|path| {
                    sources.get(path).is_some_and(|source| {
                        may_load_module(&mask_comments_and_strings(source), stem)
                    })
                });
            let mut segments = parent.clone();
            segments.push(name.clone());
            let mut moved = vec![(key, segments.clone())];
            if folder {
                for (place, paths) in by_place
                    .range(layout.clone()..)
                    .take_while(|(place, _)| place.starts_with(&layout))
                    .filter(|(place, _)| place.len() > layout.len())
                {
                    let mut below = segments.clone();
                    below.extend_from_slice(&place[layout.len()..]);
                    moved.extend(paths.iter().map(|path| (path.clone(), below.clone())));
                }
            }
            if declared_in_place {
                return None;
            }
            taken.push(segments);
            for (path, segments) in moved {
                if shares_path {
                    alternatives.insert(path.clone());
                }
                if placed.insert(path, segments).is_some() {
                    return None;
                }
            }
        }
    }
    // A file at a module's default place is compiled by nothing here, yet its
    // place spells the moved module's path. One that is moved itself, such as
    // `os/linux.rs` for `mod os;`, leaves that place.
    let default_taken = taken.iter().any(|segments| {
        by_place
            .range(segments.clone()..)
            .take_while(|(place, _)| place.starts_with(segments.as_slice()))
            .flat_map(|(_, paths)| paths)
            .any(|path| !placed.contains_key(path))
    });
    if default_taken {
        return None;
    }
    // A moved file that moves others would need its own path first.
    declared
        .iter()
        .all(|(file, _)| !placed.contains_key(&normalize_path(file)))
        .then_some(MovedFiles {
            segments: placed,
            alternatives,
        })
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

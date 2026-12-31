//! #23237: the files a `#[cfg_attr(.., path = "..")] mod name;` may load.
//!
//! The declaration loads one of a few files, and which one depends on the
//! build. When all of them can be written down, only these lose their place
//! in a crate, with the files that a loaded one declares as modules. Every
//! other file is compiled where the rest of the index says.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use super::build_output::{call_text, includes_build_output};
use super::{
    ModulePathTarget, RustIndex, cfg_attr_may_introduce_path, mask_comments_and_strings,
    source_may_declare_file_module, whole_word_offsets,
};
use crate::analysis::syntax::unresolved_module_path_literals;

/// Every indexed file such a declaration may load, or `None` when a target is
/// no plain literal, names a file ripr did not index, or loads others through
/// a `#[path]` or an `include!` of its own.
pub(super) fn conditional_mounts(index: &RustIndex) -> Option<BTreeSet<PathBuf>> {
    let mut mounts = BTreeSet::new();
    for (file, facts) in index.files().iter() {
        let unknown: Vec<&str> = facts
            .module_declarations
            .iter()
            .filter(|declaration| declaration.path_target == ModulePathTarget::Unknown)
            .map(|declaration| declaration.name.trim_start_matches("r#"))
            .collect();
        if unknown.is_empty() {
            continue;
        }
        let file = plain(file);
        let directory = file.parent()?;
        for literal in unresolved_module_path_literals(&facts.source)? {
            let target = below(directory, &literal)?;
            let source = indexed_source(index, &target)?;
            mounts.extend(loaded_with(index, file, &target, source)?);
        }
        // Without the attribute, the module is at its default place, beside
        // the file or below the directory of its name.
        for name in unknown {
            for parent in [directory.to_path_buf(), file.with_extension("")] {
                for target in [
                    parent.join(name).with_extension("rs"),
                    parent.join(name).join("mod.rs"),
                ] {
                    if let Some(source) = indexed_source(index, &target) {
                        mounts.extend(loaded_with(index, file, &target, source)?);
                    }
                }
            }
        }
    }
    Some(mounts)
}

/// `target`, and every indexed file its own modules may be: those below its
/// directory when it declares any. `file`, which loads it, is none of them: a
/// module cannot hold itself.
fn loaded_with(
    index: &RustIndex,
    file: &Path,
    target: &Path,
    source: &str,
) -> Option<BTreeSet<PathBuf>> {
    let mut files = BTreeSet::from([target.to_path_buf()]);
    if !source_may_declare_file_module(source) {
        return (!mounts_by_path(source)).then_some(files);
    }
    let directory = target.parent()?;
    for (path, facts) in index.files().iter() {
        let path = plain(path);
        if path != file && path.starts_with(directory) {
            files.insert(path.to_path_buf());
            if mounts_by_path(&facts.source) {
                return None;
            }
        }
    }
    Some(files)
}

/// Whether `source` may load a file by a path it writes. An `include!` of the
/// package's build output is judged with the output itself (#23287).
fn mounts_by_path(source: &str) -> bool {
    let masked = mask_comments_and_strings(source);
    let compact: String = masked.chars().filter(|ch| !ch.is_whitespace()).collect();
    ["#[path", "#![path", "r#path"]
        .iter()
        .any(|spelling| compact.contains(spelling))
        || cfg_attr_may_introduce_path(&compact)
        || whole_word_offsets(&masked, "include")
            .into_iter()
            .any(|offset| {
                masked[offset + "include".len()..]
                    .trim_start()
                    .starts_with('!')
                    && !call_text(source, &masked, offset).is_some_and(includes_build_output)
            })
}

fn plain(file: &Path) -> &Path {
    file.strip_prefix("./").unwrap_or(file)
}

fn indexed_source<'index>(index: &'index RustIndex, file: &Path) -> Option<&'index str> {
    index
        .files()
        .get(file)
        .or_else(|| index.files().get(&Path::new("./").join(file)))
        .map(|facts| facts.data().source.as_ref())
}

/// `literal` read beside `directory`, or `None` when it leaves the workspace.
fn below(directory: &Path, literal: &str) -> Option<PathBuf> {
    let mut path = directory.to_path_buf();
    for component in Path::new(literal).components() {
        match component {
            Component::Normal(name) => path.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                if !path.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(path)
}

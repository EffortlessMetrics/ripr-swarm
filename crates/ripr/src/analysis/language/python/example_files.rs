//! Python example files that no test uses (#21428).
//!
//! A project's `examples/` folder holds demo programs. Nothing imports them,
//! and most projects never test them, so a changed one is example code, as a
//! Cargo example is for Rust.
//!
//! The name alone is not enough. The folder must sit beside the project's
//! packaging file and not be a package, and no test may lie in it or name it.
//! A project that does test its examples keeps the findings on them.

use super::source_utils::is_test_file;
use crate::analysis::committed_source::read_source_bytes;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const FOLDER: &str = "examples";

/// Files that mark the folder above `examples/` as a Python project.
const PACKAGING_FILES: [&str; 3] = ["pyproject.toml", "setup.py", "setup.cfg"];

/// Whether `file` is example code that no test in `sources` uses. `sources`
/// holds the text of every Python file of the workspace.
pub(super) fn is_untested_example(
    root: &Path,
    file: &Path,
    sources: &HashMap<PathBuf, String>,
) -> bool {
    // The outermost folder of that name: an example may hold its own.
    let Some(folder) = file
        .ancestors()
        .skip(1)
        .filter(|directory| directory.file_name() == Some(OsStr::new(FOLDER)))
        .last()
    else {
        return false;
    };
    let project = folder.parent().unwrap_or(Path::new(""));
    let is_file = |path: &Path| matches!(read_source_bytes(root, path), Ok(Some(_)));
    sources.get(file).is_some_and(|text| !text.contains(">>>"))
        && PACKAGING_FILES
            .iter()
            .any(|name| is_file(&project.join(name)))
        && !sources.contains_key(&folder.join("__init__.py"))
        && !sources
            .iter()
            .filter(|(path, _)| {
                is_test_file(path) || path.file_name() == Some(OsStr::new("conftest.py"))
            })
            .any(|(path, text)| path.starts_with(folder) || names_the_folder(text))
}

/// Whether a test's text names the folder: in an import, as a path
/// (`examples/app.py`), as a module (`examples.app`) or as a whole string.
/// The word in a sentence does not count.
fn names_the_folder(text: &str) -> bool {
    text.match_indices(FOLDER).any(|(start, word)| {
        let before = &text[..start];
        let after = &text[start + word.len()..];
        if before.ends_with(is_name_character) || after.starts_with(is_name_character) {
            return false;
        }
        let quoted = before.ends_with(['"', '\'']) && after.starts_with(['"', '\'']);
        let path = after.starts_with(['/', '\\']) || before.ends_with(['/', '\\']);
        let module = after
            .strip_prefix('.')
            .is_some_and(|rest| rest.starts_with(is_name_character));
        let statement = before[before.rfind('\n').map_or(0, |at| at + 1)..].trim_start();
        let imported = ["import ", "from "]
            .iter()
            .any(|keyword| statement.starts_with(keyword));
        quoted || path || module || imported
    })
}

fn is_name_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

#[cfg(test)]
mod tests;

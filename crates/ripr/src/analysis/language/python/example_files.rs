//! Python example files that no test uses (#21428).
//!
//! A project's `examples/` folder holds demo programs. Nothing imports them,
//! and most projects never test them, so a changed one is example code, as a
//! Cargo example is for Rust.
//!
//! The name alone is not enough. The folder must sit beside the project's
//! packaging file and not be a package. No test may lie in it or name it, no
//! other Python file may import from it, and the pytest settings must not name
//! it. A project that does test its examples keeps the findings on them.

use super::source_utils::is_test_file;
use crate::analysis::committed_source::read_source_bytes;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const FOLDER: &str = "examples";

/// Files that mark the folder above `examples/` as a Python project.
const PACKAGING_FILES: [&str; 3] = ["pyproject.toml", "setup.py", "setup.cfg"];

/// Files that may hold pytest settings, and whether pytest or tox owns the
/// whole file. In the others only the pytest section counts: linters and
/// package lists name the folder too.
const PYTEST_FILES: [(&str, bool); 7] = [
    ("pytest.toml", true),
    (".pytest.toml", true),
    ("pytest.ini", true),
    (".pytest.ini", true),
    ("tox.ini", true),
    ("pyproject.toml", false),
    ("setup.cfg", false),
];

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
    let read = |path: PathBuf| read_source_bytes(root, &path);
    sources.get(file).is_some_and(|text| !text.contains(">>>"))
        && PACKAGING_FILES
            .iter()
            .any(|name| matches!(read(project.join(name)), Ok(Some(_))))
        && !sources.contains_key(&folder.join("__init__.py"))
        && !sources.iter().any(|(path, text)| {
            let inside = path.starts_with(folder);
            if is_test_file(path) || path.file_name() == Some(OsStr::new("conftest.py")) {
                inside || names_the_folder(text)
            } else {
                !inside && uses(text).any(|(before, _)| in_an_import(before))
            }
        })
        && !folder.ancestors().skip(1).any(|directory| {
            PYTEST_FILES.iter().any(|(name, whole)| {
                match read(directory.join(name)) {
                    Ok(None) => false,
                    Ok(Some(bytes)) => {
                        settings_name_the_folder(&String::from_utf8_lossy(&bytes), *whole)
                    }
                    // Settings that exist but cannot be read may name it.
                    Err(error) => error.kind() != std::io::ErrorKind::NotFound,
                }
            })
        })
}

/// Whether pytest settings name the folder, as `pythonpath` or `testpaths` do.
fn settings_name_the_folder(text: &str, whole: bool) -> bool {
    let mut counts = whole;
    text.lines().any(|line| {
        if !whole && line.starts_with('[') {
            counts = line.contains("pytest");
        }
        // `pytest.ini_options.testpaths = [..]` below `[tool]`.
        (counts || line.contains("pytest.ini_options")) && uses(line).next().is_some()
    })
}

/// Whether a test's text names the folder: in an import, as a path or pattern
/// (`examples/app.py`, `examples*`), as a module (`examples.app`, also one
/// built from parts) or as a whole string. The word in a sentence does not
/// count.
fn names_the_folder(text: &str) -> bool {
    uses(text).any(|(before, after)| {
        let opens = before.ends_with(['"', '\'']);
        let closes = |rest: &str| rest.starts_with(['"', '\'']);
        let path = after.starts_with(['/', '\\', '*']) || before.ends_with(['/', '\\']);
        let module = after.strip_prefix('.').is_some_and(|rest| {
            rest.starts_with(is_name_character)
                || rest.starts_with(['{', '%'])
                || (opens && closes(rest))
        });
        (opens && closes(after)) || path || module || in_an_import(before)
    })
}

/// The text before and after each use of the folder's name as a whole word.
fn uses(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.match_indices(FOLDER)
        .map(|(start, word)| (&text[..start], &text[start + word.len()..]))
        .filter(|(before, after)| {
            !before.ends_with(is_name_character) && !after.starts_with(is_name_character)
        })
}

/// Whether the line so far is an import statement.
fn in_an_import(before: &str) -> bool {
    let line = before[before.rfind('\n').map_or(0, |at| at + 1)..].trim_start();
    ["import ", "from "]
        .iter()
        .any(|keyword| line.starts_with(keyword))
}

fn is_name_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

#[cfg(test)]
mod tests;

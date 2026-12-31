//! Physical isolation admission for this small truthiness capability only.
//! This does not replace the general Python walker or infer namespace effects.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_ENTRIES: usize = 512;
const MAX_DEPTH: usize = 16;
const IMPORT_ARTIFACTS: [&str; 9] = ["pyc", "pyo", "pyd", "so", "dll", "zip", "egg", "whl", "pth"];
const PYTEST_CONFIGS: [&str; 7] = [
    "pytest.ini",
    ".pytest.ini",
    "pytest.toml",
    ".pytest.toml",
    "tox.ini",
    "setup.cfg",
    "pyproject.toml",
];

/// Exactly two nonempty Python sources in the current bounded physical view.
/// Generated/excluded paths are inspected too. Empty package initializers are
/// inert; any omitted/error/opaque state withholds this capability's credit.
pub(super) fn closed_sources(
    root: &Path,
    sources: &HashMap<PathBuf, String>,
    incomplete: bool,
    source_matches: impl Fn(&Path, &str) -> bool,
) -> Option<[PathBuf; 2]> {
    if incomplete {
        return None;
    }
    let root_metadata = fs::symlink_metadata(root).ok()?;
    if !root_metadata.is_dir() || linked(&root_metadata) {
        return None;
    }
    // Pytest can find configuration above the supplied root. Bound that
    // ancestry and refuse both present files and unresolvable states.
    let absolute_root = fs::canonicalize(root).ok()?;
    for (depth, ancestor) in absolute_root.ancestors().skip(1).enumerate() {
        if depth >= MAX_DEPTH {
            return None;
        }
        for name in PYTEST_CONFIGS {
            match fs::symlink_metadata(ancestor.join(name)) {
                Ok(_) => return None,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return None,
            }
        }
    }
    let mut pending = vec![(PathBuf::new(), 0usize)];
    let mut seen = 1usize;
    let mut python = Vec::new();
    while let Some((relative, depth)) = pending.pop() {
        if depth > MAX_DEPTH {
            return None;
        }
        for entry in fs::read_dir(root.join(&relative)).ok()? {
            let entry = entry.ok()?;
            seen += 1;
            if seen > MAX_ENTRIES {
                return None;
            }
            let name = entry.file_name();
            if !name.to_str()?.is_ascii() {
                return None;
            }
            let path = relative.join(&name);
            let metadata = fs::symlink_metadata(entry.path()).ok()?;
            let kind = metadata.file_type();
            if linked(&metadata) {
                return None;
            }
            if kind.is_dir() {
                pending.push((path, depth + 1));
                continue;
            }
            if !kind.is_file() {
                return None;
            }
            // Collection rules and addopts may prevent the apparent test from
            // running. This narrow audit does not interpret pytest configuration.
            let name_lower = name.to_str()?.to_ascii_lowercase();
            if PYTEST_CONFIGS.contains(&name_lower.as_str()) {
                return None;
            }
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            let extension = extension.to_ascii_lowercase();
            if IMPORT_ARTIFACTS.contains(&extension.as_str()) {
                return None;
            }
            if extension != "py" {
                continue;
            }
            if name.to_str()?.eq_ignore_ascii_case("__init__.py") && metadata.len() == 0 {
                continue;
            }
            python.push(path);
            if python.len() > 2 {
                return None;
            }
        }
    }
    python.sort();
    let [first, second] = python.as_slice() else {
        return None;
    };
    for path in [first, second] {
        let expected = sources.get(path)?;
        if super::super::guard_activation::folding_code_in(expected) {
            return None;
        }
        if !source_matches(&root.join(path), expected) {
            return None;
        }
    }
    Some([first.clone(), second.clone()])
}

#[cfg(windows)]
fn linked(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_type().is_symlink() || metadata.file_attributes() & 0x0000_0400 != 0
}

#[cfg(not(windows))]
fn linked(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

#[cfg(test)]
mod tests;

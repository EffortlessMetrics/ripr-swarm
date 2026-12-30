//! The Cargo workspace an analysis root is only one member of (#20826).

use crate::analysis::seam_cache::path_dependencies::member_pattern_selects;
use std::path::{Path, PathBuf};

/// The root of the enclosing workspace that lists `root` in its `members`, or
/// `None` when `root` stands alone or that cannot be shown.
///
/// A run on such a root reads one package, so what it did not find, a test
/// above all, may sit in a sibling package. The walk stays inside the
/// repository. Unsupported member patterns, an excluded path and a package
/// that is a member only through a path dependency give `None`.
pub(crate) fn enclosing_workspace(root: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    if workspace_table(&root).is_some() {
        return None;
    }
    let mut below = root.as_path();
    // A repository of its own is not part of the one around it.
    while !below.join(".git").exists() {
        let ancestor = below.parent()?;
        if let Some(workspace) = workspace_table(ancestor) {
            // Cargo stops at the first workspace above a package.
            return lists_member(&workspace, root.strip_prefix(ancestor).ok()?)
                .then(|| ancestor.to_path_buf());
        }
        below = ancestor;
    }
    None
}

fn workspace_table(dir: &Path) -> Option<toml::Table> {
    let text = crate::bounded_input::read_metadata_toml(dir.join("Cargo.toml")).ok()?;
    match text.parse::<toml::Table>().ok()?.remove("workspace")? {
        toml::Value::Table(workspace) => Some(workspace),
        _ => None,
    }
}

fn lists_member(workspace: &toml::Table, member: &Path) -> bool {
    let Some(member) = member.to_str().map(|text| text.replace('\\', "/")) else {
        return false;
    };
    let entries = |key: &str| {
        workspace
            .get(key)
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(toml::Value::as_str)
    };
    let excluded = entries("exclude").any(|path| {
        let path = path.trim_start_matches("./").trim_end_matches('/');
        member
            .strip_prefix(path)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    });
    !excluded
        && entries("members").any(|pattern| member_pattern_selects(pattern, &member) == Some(true))
}

#[cfg(test)]
mod tests;

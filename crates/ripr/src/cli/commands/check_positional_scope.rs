//! Binding of `ripr check`'s positional PATH to a repository-relative scope
//! pattern (#17936).
//!
//! `--path` takes a repository-relative pattern. The positional spelling is
//! what a shell user types, tab-completed from wherever they stand, so it
//! also accepts the two forms a shell hands over: an absolute path under the
//! analysis root, and a path relative to the current directory when that
//! directory is below the root (as Git pathspecs are). Both are rewritten to
//! the repository-relative pattern the scope filter matches; nothing here
//! decides what is in scope.

use std::path::{Component, Path, PathBuf};

/// Rewrite one positional PATH as typed into a repository-relative pattern.
///
/// - An absolute path under `root` becomes its path below the root.
/// - A relative path that exists under `cwd`, when `cwd` is a directory below
///   `root`, becomes that file's path below the root. The current-directory
///   reading wins over a same-named root-relative file, as it does for
///   `explain` selectors.
/// - Anything else (a glob, a path that exists only root-relative, a file
///   the diff deletes) is returned unchanged and keeps its root-relative
///   meaning.
///
/// # Errors
///
/// An absolute path outside the root, the root itself, or a `..` path that
/// climbs out of the root is refused with the route to fix it.
pub(super) fn bind_positional_scope_path(
    typed: &str,
    root: &Path,
    cwd: &Path,
) -> Result<String, String> {
    let path = Path::new(typed);
    if path.is_absolute() {
        let relative = relative_under_root(path, root).ok_or_else(|| outside_root(typed, root))?;
        if relative.is_empty() {
            return Err(format!(
                "PATH {typed:?} is the analysis root itself; drop it to analyze the whole diff, or name a file or directory under it"
            ));
        }
        return Ok(relative);
    }
    if typed.contains(['*', '?']) {
        return Ok(typed.to_string());
    }
    let Some(prefix) = directory_below_root(root, cwd) else {
        return Ok(typed.to_string());
    };
    if std::fs::symlink_metadata(cwd.join(path)).is_err() {
        return Ok(typed.to_string());
    }
    let relative =
        normalized_below(prefix.join(path).as_path()).ok_or_else(|| outside_root(typed, root))?;
    if relative.is_empty() {
        return Err(format!(
            "PATH {typed:?} is the analysis root itself; drop it to analyze the whole diff, or name a file or directory under it"
        ));
    }
    Ok(relative)
}

fn outside_root(typed: &str, root: &Path) -> String {
    format!(
        "PATH {typed:?} is outside the analysis root {}; pass a path under that root, or select another root with `--root <dir>`",
        crate::output::path::human_path(
            &std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
        )
    )
}

/// `cwd` relative to `root` when it is a directory strictly below it.
fn directory_below_root(root: &Path, cwd: &Path) -> Option<PathBuf> {
    let cwd = std::fs::canonicalize(cwd).ok()?;
    let root = std::fs::canonicalize(root).ok()?;
    let relative = cwd.strip_prefix(root).ok()?;
    (!relative.as_os_str().is_empty()).then(|| relative.to_path_buf())
}

/// The `/`-separated path of absolute `path` below `root`; empty for the
/// root itself, `None` when it is not under the root.
///
/// The typed spelling is tried first so a symlinked file keeps its own name.
/// Otherwise the parent directory is resolved (never the last component, for
/// the same reason), which also settles a differently spelled root: a
/// verbatim prefix, a drive letter or directory in another letter case on a
/// case-insensitive file system, or a symlinked parent.
fn relative_under_root(path: &Path, root: &Path) -> Option<String> {
    let canonical_root = std::fs::canonicalize(root).ok();
    for base in [Some(root), canonical_root.as_deref()]
        .into_iter()
        .flatten()
    {
        if let Ok(relative) = path.strip_prefix(base)
            && let Some(text) = normalized_below(relative)
        {
            return Some(text);
        }
    }
    let canonical_root = canonical_root?;
    let resolved = resolve_parent(path)?;
    normalized_below(resolved.strip_prefix(canonical_root).ok()?)
}

/// `path` with its deepest existing proper ancestor canonicalized and the
/// remaining components (a deleted file's missing directories included)
/// appended as typed.
fn resolve_parent(path: &Path) -> Option<PathBuf> {
    let mut tail = Vec::new();
    let mut current = path;
    loop {
        let Some(parent) = current.parent() else {
            // A file system root has no parent to resolve separately.
            return std::fs::canonicalize(current).ok();
        };
        tail.push(current.file_name()?.to_os_string());
        if let Ok(resolved) = std::fs::canonicalize(parent) {
            return Some(
                tail.iter()
                    .rev()
                    .fold(resolved, |path, name| path.join(name)),
            );
        }
        current = parent;
    }
}

/// A relative path as `/`-separated text with `.` dropped and `..` applied;
/// `None` when it climbs above its start or is not purely relative.
fn normalized_below(relative: &Path) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for component in relative.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
#[path = "check_positional_scope_tests.rs"]
mod tests;

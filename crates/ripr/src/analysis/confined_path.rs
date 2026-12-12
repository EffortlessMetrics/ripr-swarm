//! Confinement of a workspace-relative directory named by evidence.
//!
//! Producers (the Python verify route, #17657) and renderers (clipboard
//! commands, repair cards, review comments) share one answer to "does this
//! relative directory resolve to a real directory under the workspace?".
//! It lives here so analysis can ask it without depending on output.

/// Resolve `rel` under `workspace_root`. `None` for `.`, an absolute path, a
/// `..` component, a missing directory, or a path that canonicalizes outside
/// the workspace (for example through a symlink).
pub(crate) fn confined_nested_directory(
    workspace_root: &std::path::Path,
    rel: &str,
) -> Option<std::path::PathBuf> {
    use std::path::Component;
    if rel == "." {
        return None;
    }
    let rel_path = std::path::Path::new(rel);
    if rel_path.is_absolute()
        || rel_path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    let joined = workspace_root.join(rel_path);
    let workspace = workspace_root.canonicalize().ok()?;
    let resolved = joined.canonicalize().ok()?;
    if !resolved.is_dir() || !resolved.starts_with(&workspace) {
        return None;
    }
    Some(resolved)
}

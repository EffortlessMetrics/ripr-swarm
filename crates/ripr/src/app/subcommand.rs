//! Shared argv and repo-root helpers for `app/` subcommands ported from xtask.

use std::path::{Path, PathBuf};

/// Placeholder shown in empty-value errors for a flag value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NonEmptyPlaceholder {
    Path,
    Value,
}

impl NonEmptyPlaceholder {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Path => "<path>",
            Self::Value => "<value>",
        }
    }
}

/// Require a non-whitespace value immediately after `flag` in `args[index]`.
pub(crate) fn non_empty_arg<'a>(
    command: &str,
    args: &'a [String],
    index: usize,
    flag: &str,
    placeholder: NonEmptyPlaceholder,
) -> Result<&'a str, String> {
    let Some(value) = args.get(index) else {
        return Err(format!("missing value for {flag}; pass a value after it"));
    };
    if value.trim().is_empty() {
        return Err(format!(
            "{command} {flag} requires a non-empty value; pass `{flag} {}`",
            placeholder.as_str()
        ));
    }
    Ok(value)
}

/// Current working directory as the analyzed repository root (no extra hint).
pub(crate) fn invocation_repo_root() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|err| format!("failed to determine working directory: {err}"))
}

/// Current working directory with the standard "run ripr from an existing directory" hint.
pub(crate) fn invocation_repo_root_with_directory_hint() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|err| {
        format!("failed to determine working directory: {err}; run ripr from an existing directory")
    })
}

/// Resolve a relative selected root once against the invocation directory.
pub(crate) fn resolve_selected_root(root: &Path) -> Result<PathBuf, String> {
    if root.is_absolute() {
        return Ok(root.to_path_buf());
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(root))
        .map_err(|err| format!(
            "failed to determine working directory: {err}; run ripr from an existing directory or pass an absolute `--root`"
        ))
}

#[cfg(test)]
mod tests;

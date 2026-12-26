//! Repository-confined loader for the implicit suppression policy.
//!
//! The suppression parser and explicit `--suppression-policy` loader remain in
//! `suppressions.rs`. This wrapper owns the narrower trust boundary for the
//! repository-controlled `suppressions.path`: resolve every path component,
//! prove the final regular file remains inside the analyzed repository, and
//! only then read it.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

pub use super::suppressions_core::*;

const CONFINEMENT_REFUSAL: &str = "`suppressions.path` must resolve to a regular file inside the repository; replace the link or directory with an in-repository regular file";

/// Loads the repository-controlled implicit suppression policy after proving
/// that its resolved target remains inside `root`.
///
/// A missing ordinary path still means "no accepted debt". Existing paths
/// that cannot be resolved safely, escape through a link/reparse chain, or do
/// not name a regular file fail closed before their contents are read.
pub fn load_suppressions_for_root_at(
    root: &Path,
    relative_path: &Path,
) -> Result<Vec<SuppressionEntry>, Vec<String>> {
    let Some(path) = confined_repository_file(root, relative_path)? else {
        return Ok(Vec::new());
    };
    let text = std::fs::read_to_string(path).map_err(|err| {
        vec![format!(
            "failed to read suppression policy `{}`: {err}",
            super::path::human_path(relative_path)
        )]
    })?;
    let (entries, violations) = parse_suppressions_manifest(&text);
    if violations.is_empty() {
        Ok(entries)
    } else {
        let display = super::path::human_path(relative_path);
        Err(violations
            .into_iter()
            .map(|violation| violation.replacen(SUPPRESSIONS_PATH, &display, 1))
            .collect())
    }
}

fn confined_repository_file(
    root: &Path,
    relative_path: &Path,
) -> Result<Option<PathBuf>, Vec<String>> {
    let canonical_root = match std::fs::canonicalize(root) {
        Ok(canonical) => canonical,
        // A root that no longer exists has no policy file to read; this
        // matches the pre-confinement "missing path means no accepted debt".
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_err) => return Err(confinement_refusal()),
    };
    if !canonical_root.is_dir() {
        return Err(confinement_refusal());
    }

    let mut components = Vec::<OsString>::new();
    for component in relative_path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(value) => components.push(value.to_os_string()),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(confinement_refusal());
            }
        }
    }
    if components.is_empty() {
        return Err(confinement_refusal());
    }

    let mut candidate = canonical_root.clone();
    for (index, component) in components.iter().enumerate() {
        candidate.push(component);
        match std::fs::symlink_metadata(&candidate) {
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(confinement_refusal()),
        }

        let resolved = std::fs::canonicalize(&candidate).map_err(|_err| confinement_refusal())?;
        if !resolved.starts_with(&canonical_root) {
            return Err(confinement_refusal());
        }
        let metadata = std::fs::metadata(&resolved).map_err(|_err| confinement_refusal())?;
        let is_final = index + 1 == components.len();
        if is_final {
            return metadata
                .is_file()
                .then_some(resolved)
                .map(Some)
                .ok_or_else(confinement_refusal);
        }
        if !metadata.is_dir() {
            return Err(confinement_refusal());
        }
        candidate = resolved;
    }

    Err(confinement_refusal())
}

fn confinement_refusal() -> Vec<String> {
    vec![CONFINEMENT_REFUSAL.to_string()]
}

#[cfg(test)]
#[path = "suppressions_confined_tests.rs"]
mod tests;

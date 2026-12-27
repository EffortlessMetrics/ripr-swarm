//! Bounded, read-only access to the Julia sources of a workspace.
//!
//! Changed files are read first, so the caps can only cut context around the
//! diff. Every refused file is returned with its reason; the adapter must turn
//! those into typed limitations, never drop them.

use super::JuliaAdapter;
use crate::analysis::language::LanguageAdapter;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Julia files read in one run, changed files included.
const MAX_WORKSPACE_FILES: usize = 4000;
/// Bytes read from one file.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Bytes read in one run.
const MAX_WORKSPACE_BYTES: u64 = 64 * 1024 * 1024;
/// Directory entries visited in one run.
const MAX_WALK_ENTRIES: usize = 200_000;

/// The Julia sources one run may use, keyed by workspace-relative path.
#[derive(Debug, Default)]
pub(super) struct JuliaWorkspace {
    /// Source text with line feeds only and no byte-order mark.
    pub(super) sources: BTreeMap<PathBuf, String>,
    /// Files that were found but not read, with the reason.
    pub(super) refused: Vec<(PathBuf, String)>,
    /// The directory walk stopped at its entry limit, so files may be missing
    /// from both lists.
    pub(super) walk_stopped: bool,
}

/// Read the changed Julia files, then the rest of the workspace in path order,
/// inside the caps above.
pub(super) fn read_julia_workspace(
    root: &Path,
    changed: &BTreeSet<PathBuf>,
) -> Result<JuliaWorkspace, String> {
    let mut discovered = BTreeSet::new();
    let mut entries_left = MAX_WALK_ENTRIES;
    let walk_stopped = !walk(root, root, &mut entries_left, &mut discovered)?;
    let mut workspace = JuliaWorkspace {
        walk_stopped,
        ..JuliaWorkspace::default()
    };
    let mut bytes_left = MAX_WORKSPACE_BYTES;
    let context = discovered.iter().filter(|path| !changed.contains(*path));
    for (index, path) in changed.iter().chain(context).enumerate() {
        crate::analysis::cancellation::checkpoint()?;
        if index >= MAX_WORKSPACE_FILES {
            workspace.refused.push((
                path.clone(),
                format!("over the {MAX_WORKSPACE_FILES}-file limit"),
            ));
            continue;
        }
        match read_julia_source(root, path, &mut bytes_left) {
            Ok(Some(source)) => {
                workspace.sources.insert(path.clone(), source);
            }
            // Absent from the analyzed revision: not source.
            Ok(None) => {}
            Err(reason) => workspace.refused.push((path.clone(), reason)),
        }
    }
    Ok(workspace)
}

/// Read one file from the analyzed revision (the committed bytes in a
/// committed-history diff, the working tree otherwise). `None` when the file
/// is not part of that revision.
fn read_julia_source(
    root: &Path,
    relative: &Path,
    bytes_left: &mut u64,
) -> Result<Option<String>, String> {
    let limit = MAX_FILE_BYTES.min(*bytes_left);
    let refuse = || {
        if limit < MAX_FILE_BYTES {
            format!("over the {MAX_WORKSPACE_BYTES}-byte limit for one run")
        } else {
            format!("over the {MAX_FILE_BYTES}-byte limit for one file")
        }
    };
    if std::fs::symlink_metadata(root.join(relative)).is_ok_and(|meta| meta.len() > limit) {
        return Err(refuse());
    }
    let Some(bytes) = crate::analysis::committed_source::read_source_bytes(root, relative)
        .map_err(|error| format!("read failed: {error}"))?
    else {
        return Ok(None);
    };
    let length = bytes.len() as u64;
    if length > limit {
        return Err(refuse());
    }
    let text = String::from_utf8(bytes).map_err(|error| format!("not UTF-8: {error}"))?;
    *bytes_left = bytes_left.saturating_sub(length);
    let text = text
        .strip_prefix('\u{feff}')
        .map(str::to_owned)
        .unwrap_or(text);
    Ok(Some(ripr_contract::analysis::source_text::lf_string(text)))
}

/// `false` when the entry limit stopped the walk. Links are not followed.
fn walk(
    root: &Path,
    dir: &Path,
    entries_left: &mut usize,
    out: &mut BTreeSet<PathBuf>,
) -> Result<bool, String> {
    crate::analysis::cancellation::checkpoint()?;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(true);
    };
    for entry in entries.flatten() {
        let Some(left) = entries_left.checked_sub(1) else {
            return Ok(false);
        };
        *entries_left = left;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            if !crate::config::language_detection::is_skipped_walk_dir(&path)
                && !walk(root, &path, entries_left, out)?
            {
                return Ok(false);
            }
        } else if kind.is_file()
            && JuliaAdapter.accepts_path(&path)
            && let Ok(relative) = path.strip_prefix(root)
        {
            out.insert(relative.to_path_buf());
        }
    }
    Ok(true)
}

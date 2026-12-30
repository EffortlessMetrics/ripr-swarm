//! The root an implicit run analyzes. One owner: `ripr check` and the other
//! `--root` commands resolve through it, and `enclosing_package` derives the
//! root it names from it (#20825).

use std::path::{Path, PathBuf};

use crate::git::WorkTreeRootProbe;

pub(crate) fn resolve_workspace_root(start: &Path) -> Result<Option<PathBuf>, String> {
    let start = std::fs::canonicalize(start).map_err(|error| {
        format!(
            "resolve implicit workspace root from {} failed: {error}",
            start.display()
        )
    })?;

    for ancestor in start.ancestors() {
        if manifest_declares_workspace(&ancestor.join("Cargo.toml")) {
            return Ok(Some(ancestor.to_path_buf()));
        }
        // Verified roots and unverified markers bound the walk: an enclosing
        // workspace must not claim a repository Git cannot inspect either.
        match implicit_git_boundary(ancestor)? {
            Some(WorkTreeRootProbe::Root | WorkTreeRootProbe::Unverified) => break,
            Some(WorkTreeRootProbe::InsideWorkTree) | None => {}
        }
    }
    Ok(None)
}

/// The Cargo package directory that encloses `root` when `root` itself holds
/// no `Cargo.toml` (#21182). A root such as `repo/src` reads a changed
/// `src/price.rs` as the loose file `price.rs`: no package owns it, no
/// production file is considered, and a diff-scoped report over it is empty.
/// The walk stops at the Git top level, like implicit root resolution, so a
/// manifest outside the repository is never named. `None` when the root is
/// its own package or repository, or when nothing above it is a package.
pub(crate) fn enclosing_cargo_package_above(root: &Path) -> Option<PathBuf> {
    let start = std::fs::canonicalize(root).ok()?;
    if start.join("Cargo.toml").is_file() {
        return None;
    }
    for dir in start.ancestors() {
        if dir != start && dir.join("Cargo.toml").is_file() {
            return Some(dir.to_path_buf());
        }
        match implicit_git_boundary(dir) {
            Ok(Some(WorkTreeRootProbe::InsideWorkTree) | None) => {}
            Ok(Some(WorkTreeRootProbe::Root | WorkTreeRootProbe::Unverified)) | Err(_) => {
                return None;
            }
        }
    }
    None
}

/// The nearest directory at or above `start`, up to `package`, that holds a
/// `Cargo.toml`: the manifest directory that owns a Rust file in `start`.
/// `package` holds one, so the walk ends there at the latest.
pub(crate) fn owning_manifest_dir<'a>(start: &'a Path, package: &'a Path) -> &'a Path {
    for dir in start.ancestors() {
        if dir == package || dir.join("Cargo.toml").is_file() {
            return dir;
        }
        if !dir.starts_with(package) {
            break;
        }
    }
    package
}

pub(super) fn implicit_git_boundary(dir: &Path) -> Result<Option<WorkTreeRootProbe>, String> {
    let marker = dir.join(".git");
    if std::fs::symlink_metadata(&marker).is_err() {
        return Ok(None);
    }
    // A dangling or cyclic marker is still a boundary, but Git cannot
    // certify its target. Do not let an enclosing workspace claim this root.
    if !marker.exists() {
        return Ok(Some(WorkTreeRootProbe::Unverified));
    }
    crate::git::probe_work_tree_root(dir)
        .map(Some)
        .map_err(|error| {
            format!(
                "{error}; cannot verify implicit Git root at {}",
                dir.display()
            )
        })
}

pub(super) fn manifest_declares_workspace(manifest: &Path) -> bool {
    crate::bounded_input::read_metadata_toml(manifest)
        .ok()
        .and_then(|contents| toml::from_str::<toml::Value>(&contents).ok())
        .is_some_and(|document| document.get("workspace").is_some_and(toml::Value::is_table))
}

/// Why an implicit run moved away from the current directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImplicitRootReason {
    Workspace,
    Package,
    /// #4553: JavaScript and Python workspace declarations.
    PnpmWorkspace,
    PackageJsonWorkspaces,
    UvWorkspace,
    GitTopLevel,
}

impl ImplicitRootReason {
    pub(crate) fn disclosure(self) -> &'static str {
        match self {
            Self::Workspace => "Cargo.toml contains [workspace]",
            Self::Package => "nearest Cargo.toml",
            Self::PnpmWorkspace => "pnpm-workspace.yaml",
            Self::PackageJsonWorkspaces => "package.json declares workspaces",
            Self::UvWorkspace => "pyproject.toml contains [tool.uv.workspace]",
            Self::GitTopLevel => "git top level; no Cargo.toml found",
        }
    }
}

/// Resolve the root an implicit run analyzes from `start`.
///
/// A `[workspace]` manifest anywhere above wins. Otherwise the nearest
/// ancestor holding a `Cargo.toml`, a JavaScript or Python workspace
/// declaration (`pnpm-workspace.yaml`, a `package.json` with `workspaces`,
/// a `pyproject.toml` with `[tool.uv.workspace]`), or a verified Git top level is the
/// root. So a run from `repo/src` of a single-crate repo analyzes the crate
/// instead of silently scoping the diff to `src/` and reporting a clean,
/// complete result (#4610), and a run from one package of a pnpm/npm/yarn/bun
/// or uv monorepo analyzes the workspace, where sibling-package tests are
/// visible (#4553). The walk stops at the git top level so a stray manifest
/// outside the repository is never adopted. An unverified `.git` entry bounds
/// traversal without becoming a root; absent a local manifest, retain `start`.
pub(crate) fn resolve_project_root(
    start: &Path,
) -> Result<Option<(PathBuf, ImplicitRootReason)>, String> {
    if let Some(root) = resolve_workspace_root(start)? {
        return Ok(Some((root, ImplicitRootReason::Workspace)));
    }
    let start = std::fs::canonicalize(start).map_err(|error| {
        format!(
            "resolve implicit project root from {} failed: {error}",
            start.display()
        )
    })?;
    for ancestor in start.ancestors() {
        if ancestor.join("Cargo.toml").is_file() {
            return Ok(Some((ancestor.to_path_buf(), ImplicitRootReason::Package)));
        }
        if let Some(reason) = non_cargo_workspace_marker(ancestor) {
            return Ok(Some((ancestor.to_path_buf(), reason)));
        }
        match implicit_git_boundary(ancestor)? {
            Some(WorkTreeRootProbe::Root) => {
                return Ok(Some((
                    ancestor.to_path_buf(),
                    ImplicitRootReason::GitTopLevel,
                )));
            }
            Some(WorkTreeRootProbe::Unverified) => break,
            Some(WorkTreeRootProbe::InsideWorkTree) | None => {}
        }
    }
    Ok(None)
}

/// Read a probe file only when it is a regular file. Opening a FIFO named
/// like a manifest would block this implicit-root probe forever (#11579).
fn read_regular_file_to_string(path: &Path) -> std::io::Result<String> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    std::fs::read_to_string(path)
}

fn non_cargo_workspace_marker(dir: &Path) -> Option<ImplicitRootReason> {
    if dir.join("pnpm-workspace.yaml").is_file() {
        return Some(ImplicitRootReason::PnpmWorkspace);
    }
    if read_regular_file_to_string(&dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .as_ref()
        .is_some_and(crate::config::package_json_declares_workspace)
    {
        return Some(ImplicitRootReason::PackageJsonWorkspaces);
    }
    if crate::bounded_input::read_metadata_toml(dir.join("pyproject.toml"))
        .ok()
        .and_then(|text| toml::from_str::<toml::Value>(&text).ok())
        .is_some_and(|document| {
            document
                .get("tool")
                .and_then(|tool| tool.get("uv"))
                .and_then(|uv| uv.get("workspace"))
                .is_some_and(toml::Value::is_table)
        })
    {
        return Some(ImplicitRootReason::UvWorkspace);
    }
    None
}

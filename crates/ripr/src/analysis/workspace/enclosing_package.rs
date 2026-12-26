//! A selected root that lies inside a Cargo package without being one (#20825).
//!
//! Such a root (`crate/src`) has no manifest to analyze, so every surface that
//! names a root asks this one owner which directory to name instead. The
//! directory is whatever [`resolve_project_root`] answers, so it is the root
//! plain `ripr check` resolves from there.

use std::path::{Path, PathBuf};

use super::project_root::{
    implicit_git_boundary, manifest_declares_workspace, resolve_project_root,
};
use crate::git::WorkTreeRootProbe;

/// The Cargo project that holds a root with no manifest of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EnclosingCargoPackage {
    /// Directory of the nearest ancestor `Cargo.toml`.
    pub(crate) package_root: PathBuf,
    /// The root to rerun with: what plain `ripr check` resolves from here.
    pub(crate) analysis_root: PathBuf,
}

impl EnclosingCargoPackage {
    /// How messages name `package_root`: a virtual workspace manifest
    /// declares no package.
    pub(crate) fn noun(&self) -> &'static str {
        let manifest = self.package_root.join("Cargo.toml");
        let declares_package = crate::bounded_input::read_metadata_toml(&manifest)
            .ok()
            .and_then(|text| toml::from_str::<toml::Value>(&text).ok())
            .is_some_and(|document| document.get("package").is_some());
        if !declares_package && manifest_declares_workspace(&manifest) {
            "Cargo project"
        } else {
            "Cargo package"
        }
    }
}

/// The enclosing package of `root`, or `None` when `root` declares a manifest,
/// holds one below it, is itself the root an implicit run resolves, or has no
/// ancestor manifest up to the Git top-level. Without a `.git` marker nothing
/// is adopted, so a stray manifest above an unversioned directory is never
/// named.
pub(crate) fn enclosing_cargo_package(root: &Path) -> Option<EnclosingCargoPackage> {
    let start = std::fs::canonicalize(root).ok()?;
    if start.join("Cargo.toml").is_file() {
        return None;
    }
    let package_root = package_below_git_top_level(&start)?;
    let (analysis_root, _) = resolve_project_root(&start).ok()??;
    // Manifests below the root keep it analyzable on its own.
    if analysis_root == start
        || !crate::analysis::seam_cache::workspace_manifest_dir_prefixes(&start).is_empty()
    {
        return None;
    }
    Some(EnclosingCargoPackage {
        package_root,
        analysis_root,
    })
}

/// The nearest ancestor of `start` holding a `Cargo.toml`, only when a
/// verified Git top-level bounds the walk at or above it.
fn package_below_git_top_level(start: &Path) -> Option<PathBuf> {
    let mut package_root = None;
    for ancestor in start.ancestors() {
        if package_root.is_none() && ancestor.join("Cargo.toml").is_file() {
            package_root = Some(ancestor.to_path_buf());
        }
        match implicit_git_boundary(ancestor).ok()? {
            Some(WorkTreeRootProbe::Root) => return package_root,
            Some(WorkTreeRootProbe::Unverified) => return None,
            Some(WorkTreeRootProbe::InsideWorkTree) | None => {}
        }
    }
    None
}

#[cfg(test)]
mod tests;

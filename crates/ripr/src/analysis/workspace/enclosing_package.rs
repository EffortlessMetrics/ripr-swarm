//! A selected root that lies inside a Cargo package without being one (#20825).
//!
//! Such a root (`crate/src`) has no manifest to analyze, so every surface that
//! names a root asks this one owner which directory to name instead.

use std::path::{Path, PathBuf};

/// The Cargo project that holds a root with no manifest of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EnclosingCargoPackage {
    /// Directory of the nearest ancestor `Cargo.toml`.
    pub(crate) package_root: PathBuf,
    /// The root to rerun with: what plain `ripr check` resolves from here,
    /// the enclosing `[workspace]` if there is one, else `package_root`.
    pub(crate) analysis_root: PathBuf,
}

/// The enclosing package of `root`, or `None` when `root` declares a manifest,
/// holds one below it, or has no ancestor manifest up to the Git top-level.
/// Without a `.git` marker nothing is adopted, so a stray manifest above an
/// unversioned directory is never named.
pub(crate) fn enclosing_cargo_package(root: &Path) -> Option<EnclosingCargoPackage> {
    let start = std::fs::canonicalize(root).ok()?;
    let mut package_root: Option<&Path> = None;
    let mut workspace_root: Option<&Path> = None;
    let mut bounded = false;
    for ancestor in start.ancestors() {
        let manifest = ancestor.join("Cargo.toml");
        if manifest.is_file() {
            // The root declares its own manifest: nothing encloses it.
            if ancestor == start.as_path() {
                return None;
            }
            package_root = package_root.or(Some(ancestor));
            if workspace_root.is_none() && declares_workspace(&manifest) {
                workspace_root = Some(ancestor);
            }
        }
        if ancestor.join(".git").exists() {
            bounded = true;
            break;
        }
    }
    let package_root = package_root.filter(|_| bounded)?;
    // Manifests below the root keep it analyzable on its own.
    if !crate::analysis::seam_cache::workspace_manifest_dir_prefixes(&start).is_empty() {
        return None;
    }
    Some(EnclosingCargoPackage {
        package_root: package_root.to_path_buf(),
        analysis_root: workspace_root.unwrap_or(package_root).to_path_buf(),
    })
}

fn declares_workspace(manifest: &Path) -> bool {
    crate::bounded_input::read_metadata_toml(manifest)
        .ok()
        .and_then(|text| toml::from_str::<toml::Value>(&text).ok())
        .is_some_and(|document| document.get("workspace").is_some_and(toml::Value::is_table))
}

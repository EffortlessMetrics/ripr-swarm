//! Shared language path contracts and the per-language configuration the
//! adapters read.

pub mod languages;
pub mod preview_excluded;
pub mod typescript;

pub use languages::{PythonLanguageConfig, TypescriptLanguageConfig};

/// Structural package workspace marker shared by CLI roots and TypeScript
/// package discovery. Arrays and objects (including Yarn's object form) mark
/// workspaces; scalars do not. This does not validate members, globs, or schemas.
pub fn package_json_declares_workspace(manifest: &serde_json::Value) -> bool {
    manifest
        .get("workspaces")
        .is_some_and(|workspaces| workspaces.is_array() || workspaces.is_object())
}

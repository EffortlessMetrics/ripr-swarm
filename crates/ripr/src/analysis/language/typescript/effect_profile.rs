//! Manifest-backed Effect API profiles. Version-sensitive facts are derived at
//! analysis time, never persisted in the source-only TypeScript fact cache.

use std::path::{Path, PathBuf};

/// The supported major declared by the package containing a test or owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EffectVersion {
    V3,
    V4,
    Unresolved,
}

impl EffectVersion {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::V3 => "effect3",
            Self::V4 => "effect4",
            Self::Unresolved => "unresolved",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct EffectProfile {
    pub(crate) version: EffectVersion,
    /// The package declares a test adapter compatible with this API profile.
    pub(crate) adapter_compatible: bool,
    pub(crate) manifest: Option<PathBuf>,
    pub(crate) reason: &'static str,
}

const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const MIN_EFFECT_V3: (u64, u64, u64) = (3, 22, 4);
const MIN_EFFECT_V4: (u64, u64, u64) = (4, 2, 1);

/// Resolve only an unambiguous stable declaration within the qualified library
/// profiles, including for ordinary explicit runners. Catalogs, aliases,
/// prereleases, old libraries and cross-major ranges are unknown. This describes
/// the declared API, not an assertion about installed bytes.
pub(crate) fn resolve(file: &Path, root: &Path) -> EffectProfile {
    let workspace_root = root;
    let Ok(root) = std::fs::canonicalize(root) else {
        return unknown(None, "effect_workspace_unreadable");
    };
    let file = if file.is_absolute() {
        file.to_path_buf()
    } else {
        root.join(file)
    };
    let mut directory = file.parent();
    while let Some(parent) = directory {
        if !parent.starts_with(&root) {
            break;
        }
        let manifest = parent.join("package.json");
        match std::fs::symlink_metadata(&manifest) {
            Ok(metadata) => {
                if !metadata.is_file() || metadata.len() > MAX_MANIFEST_BYTES {
                    return unknown(Some(manifest), "effect_manifest_read_limit");
                }
                return read_manifest(workspace_root, &root, manifest);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return unknown(Some(manifest), "effect_manifest_unreadable"),
        }
        if parent == root.as_path() {
            break;
        }
        directory = parent.parent();
    }
    unknown(None, "effect_version_unresolved")
}

fn unknown(manifest: Option<PathBuf>, reason: &'static str) -> EffectProfile {
    EffectProfile {
        version: EffectVersion::Unresolved,
        adapter_compatible: false,
        manifest,
        reason,
    }
}

/// `path` lies under the canonical root. The bounded reader is keyed by the
/// workspace root as the caller spelled it, so the same file is named there.
fn read_manifest(workspace_root: &Path, canonical_root: &Path, path: PathBuf) -> EffectProfile {
    let Ok(relative) = path.strip_prefix(canonical_root) else {
        return unknown(Some(path), "effect_manifest_unreadable");
    };
    let Ok(text) =
        super::bounded_read::read_config_capped(workspace_root, &workspace_root.join(relative))
    else {
        return unknown(Some(path), "effect_manifest_unreadable");
    };
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return unknown(Some(path), "effect_manifest_read_limit");
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return unknown(Some(path), "effect_manifest_invalid");
    };
    let mut version = None;
    for section in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        let Some(declaration) = value.get(section).and_then(|map| map.get("effect")) else {
            continue;
        };
        let Some(current) = declaration.as_str().and_then(stable_major) else {
            return unknown(Some(path), "effect_version_unresolved");
        };
        if version.is_some_and(|previous| previous != current) {
            return unknown(Some(path), "effect_version_conflict");
        }
        version = Some(current);
    }
    match version {
        Some(version) => EffectProfile {
            version,
            adapter_compatible: adapter_compatible(&value, version),
            manifest: Some(path),
            reason: "declared_stable_major",
        },
        None => unknown(Some(path), "effect_version_unresolved"),
    }
}

fn stable_major(declaration: &str) -> Option<EffectVersion> {
    let number = stable_version(declaration)?;
    match number.0 {
        3 if number >= MIN_EFFECT_V3 => Some(EffectVersion::V3),
        4 if number >= MIN_EFFECT_V4 => Some(EffectVersion::V4),
        _ => None,
    }
}

fn adapter_compatible(value: &serde_json::Value, version: EffectVersion) -> bool {
    // These are the peer ranges of the qualified adapter families. Matching
    // only the Effect major admits combinations that cannot run the test.
    let Some(adapters) = declared_versions(value, "@effect/vitest") else {
        return false;
    };
    let Some(effects) = declared_versions(value, "effect") else {
        return false;
    };
    let Some(test_runners) = declared_versions(value, "vitest") else {
        return false;
    };
    match version {
        EffectVersion::V3 => {
            adapters
                .iter()
                .all(|&(major, minor, patch)| major == 0 && minor == 30 && patch >= 1)
                && effects
                    .iter()
                    .all(|&number| number.0 == 3 && number >= MIN_EFFECT_V3)
                && test_runners
                    .iter()
                    .all(|&number| (number.0 == 3 && number >= (3, 2, 0)) || number.0 == 4)
        }
        EffectVersion::V4 => {
            adapters
                .iter()
                .all(|&number| number.0 == 4 && number >= (4, 2, 1))
                && effects
                    .iter()
                    .all(|&number| number.0 == 4 && number >= MIN_EFFECT_V4)
                && test_runners.iter().all(|number| number.0 == 5)
        }
        EffectVersion::Unresolved => false,
    }
}

fn declared_versions(value: &serde_json::Value, package: &str) -> Option<Vec<(u64, u64, u64)>> {
    let mut versions = Vec::new();
    for section in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        let Some(declaration) = value.get(section).and_then(|map| map.get(package)) else {
            continue;
        };
        versions.push(declaration.as_str().and_then(stable_version)?);
    }
    (!versions.is_empty()).then_some(versions)
}

fn stable_version(declaration: &str) -> Option<(u64, u64, u64)> {
    let text = declaration.trim();
    let text = text
        .strip_prefix('^')
        .or_else(|| text.strip_prefix('~'))
        .unwrap_or(text);
    let mut parts = text.split('.');
    let major = parts.next()?;
    let minor = parts.next()?;
    let patch = parts.next()?;
    if parts.next().is_some()
        || [major, minor, patch].iter().any(|part| {
            part.is_empty()
                || (part.len() > 1 && part.starts_with('0'))
                || !part.bytes().all(|byte| byte.is_ascii_digit())
        })
    {
        return None;
    }
    Some((
        major.parse().ok()?,
        minor.parse().ok()?,
        patch.parse().ok()?,
    ))
}

#[cfg(test)]
mod tests;

//! Stored readings of one file's module declarations and gates
//! (`repo-module-readings`, #11613).
//!
//! `ModuleDeclarations` parses every file that may declare a module or hold a
//! gate, on every run. What one file adds is a pure function of its path and
//! its text, so an entry named by both serves the next run without a parse.
//!
//! The file name is a SHA-256 over the analyzer identity, the path and the
//! text, so only the same build and inputs find an entry; the analyzer
//! identity and the payload digest must also match. Entries are written once
//! and never rewritten. Every failure (untrusted or unusable base,
//! unreadable, oversized, corrupt, other build) is a miss.

use super::{
    CacheLayer, cache_base_untrusted_reason, cache_dir_not_a_directory_reason, cache_layer_dir,
    encode_integrity_body_compact, semantic_body_digest,
};
use sha2::Digest;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// On-disk shape version. Bump when [`ModuleReadingEnvelope`] or
/// [`StoredModuleReading`] changes shape. What a reading means is gated by
/// the analyzer identity, which changes with every build of different source.
const MODULE_READING_CACHE_SCHEMA_VERSION: &str = "0.1";

const MODULE_READING_DIGEST_DOMAIN: &str = "ripr-cache:ModuleReadingEnvelope:v1";

/// Largest entry this layer reads or writes. An entry holds one file's module
/// and item names, normally well under a kilobyte.
const MAX_ENTRY_BYTES: u64 = 4 * 1024 * 1024;

/// What one readable file adds to `ModuleDeclarations`, field for field. A
/// macro scope is its package, or `None` for the whole workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct StoredModuleReading {
    pub(crate) gated: BTreeSet<String>,
    pub(crate) gated_names: BTreeSet<String>,
    pub(crate) gated_files: BTreeSet<Vec<String>>,
    pub(crate) declared: BTreeSet<String>,
    pub(crate) modules: BTreeSet<String>,
    pub(crate) macro_scopes: BTreeSet<Option<String>>,
    pub(crate) retargeted: bool,
    pub(crate) unread_include: bool,
    pub(crate) sysroot_gated: BTreeSet<String>,
    pub(crate) sysroot_shadowed: bool,
    pub(crate) retarget_targets: BTreeSet<String>,
    pub(crate) retarget_names: BTreeSet<String>,
    pub(crate) retarget_opaque: bool,
    pub(crate) concat_shadowed: BTreeSet<Option<String>>,
    pub(crate) bare_concat_include: BTreeSet<Option<String>>,
    pub(crate) qualified_concat_include: bool,
    pub(crate) binds_sysroot: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ModuleReadingEnvelope {
    #[serde(default, skip_serializing)]
    payload_digest: Option<String>,
    module_reading_cache_schema_version: String,
    analyzer_version: String,
    reading: StoredModuleReading,
}

impl ModuleReadingEnvelope {
    fn expected_digest(&self) -> Result<String, String> {
        semantic_body_digest(MODULE_READING_DIGEST_DOMAIN, self)
    }
}

/// The name this build stores the reading of `source` at `file` under;
/// `None` for a path that is not UTF-8. The path is part of the name because
/// a reading resolves `#[path]` and `include!` targets and package scopes
/// against it.
pub(crate) fn module_reading_key(file: &Path, source: &str) -> Option<String> {
    let file = file.to_str()?;
    let mut hasher = sha2::Sha256::new();
    for part in [
        MODULE_READING_DIGEST_DOMAIN,
        crate::build_identity::cache_identity(),
        file,
        source,
    ] {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    Some(format!("{:x}", hasher.finalize()))
}

/// Reads and writes `{cache_base}/repo-module-readings/{schema}/{key}.json`.
pub(crate) struct RepoModuleReadingCache {
    dir: PathBuf,
    base: PathBuf,
    unusable_base_reason: OnceLock<Option<String>>,
}

impl RepoModuleReadingCache {
    pub(crate) fn at(workspace_root: &Path) -> Self {
        let dir = cache_layer_dir(workspace_root, CacheLayer::ModuleReadings)
            .join(MODULE_READING_CACHE_SCHEMA_VERSION);
        let base = dir
            .ancestors()
            .nth(2)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| dir.clone());
        Self {
            dir,
            base,
            unusable_base_reason: OnceLock::new(),
        }
    }

    /// Construct at an already resolved cache `base` (doctor's probe list).
    pub(super) fn at_base(base: &Path) -> Self {
        Self {
            dir: base
                .join(CacheLayer::ModuleReadings.name())
                .join(MODULE_READING_CACHE_SCHEMA_VERSION),
            base: base.to_path_buf(),
            unusable_base_reason: OnceLock::new(),
        }
    }

    /// The entry directory this cache writes into; `store` creates no
    /// subdirectory, hence `false`.
    pub(crate) fn entry_dir(&self) -> (PathBuf, bool) {
        (self.dir.clone(), false)
    }

    #[cfg(test)]
    pub(crate) fn at_dir(dir: PathBuf) -> Self {
        Self {
            base: dir.clone(),
            dir,
            unusable_base_reason: OnceLock::new(),
        }
    }

    fn unusable_base_reason(&self) -> Option<&str> {
        self.unusable_base_reason
            .get_or_init(|| {
                cache_dir_not_a_directory_reason(&self.base)
                    .or_else(|| cache_base_untrusted_reason(&self.base))
                    // #17514: a layer directory linked outside the base.
                    .or_else(|| super::cache_store_dir_escape_reason(&self.base, &self.dir))
            })
            .as_deref()
    }

    fn entry_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }

    /// The verified entry stored under `key`, or `None`.
    pub(crate) fn load(&self, key: &str) -> Option<StoredModuleReading> {
        if self.unusable_base_reason().is_some() {
            return None;
        }
        let bytes =
            crate::bounded_input::read_cache_file_with_limit(self.entry_path(key), MAX_ENTRY_BYTES)
                .ok()?;
        let envelope = serde_json::from_slice::<ModuleReadingEnvelope>(&bytes).ok()?;
        if envelope.module_reading_cache_schema_version != MODULE_READING_CACHE_SCHEMA_VERSION
            || envelope.analyzer_version != crate::build_identity::cache_identity()
        {
            return None;
        }
        let expected = envelope.expected_digest().ok()?;
        (envelope.payload_digest.as_deref() == Some(expected.as_str())).then_some(envelope.reading)
    }

    /// Writes `reading` under `key` unless an entry of that name already exists.
    /// Best effort: an error leaves the next run to read the source.
    pub(crate) fn store_new(&self, key: &str, reading: &StoredModuleReading) -> Result<(), String> {
        if let Some(reason) = self.unusable_base_reason() {
            return Err(reason.to_owned());
        }
        let path = self.entry_path(key);
        // A read-only caller (#13945) creates no directory; an existing entry
        // is never rewritten.
        if crate::atomic_file::cache_mutation_suppressed(&path) || path.exists() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir).map_err(|err| {
            format!(
                "create module reading cache dir failed: {err}; \
                 set RIPR_CACHE_DIR to a writable directory and re-run"
            )
        })?;
        let envelope = ModuleReadingEnvelope {
            payload_digest: None,
            module_reading_cache_schema_version: MODULE_READING_CACHE_SCHEMA_VERSION.to_owned(),
            analyzer_version: crate::build_identity::cache_identity().to_owned(),
            reading: reading.clone(),
        };
        let bytes = encode_integrity_body_compact(&envelope, envelope.expected_digest()?)?;
        if bytes.len() as u64 > MAX_ENTRY_BYTES {
            // `load` would refuse it: the next run reads the source again.
            return Ok(());
        }
        crate::atomic_file::write_cache(&path, &bytes, "module reading cache")
    }
}

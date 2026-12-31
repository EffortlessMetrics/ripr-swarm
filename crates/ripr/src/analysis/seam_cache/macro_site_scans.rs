//! Persisted per-file macro-binding-site scans (`repo-macro-site-scans`, #11613).
//!
//! The classifier's workspace macro-site scan parses every candidate file and
//! walks it for trusted-macro binding sites on every run, a third of a warm
//! `ripr check` on a large workspace. One file's scan is a pure function of
//! its text, the scan's name inputs and the answers its three context
//! questions got (which roots name a workspace package, which `mod`
//! declarations resolved, which drop-in crates verified). An entry stores
//! every distinct question with the answer it got, and the scan's two site
//! lists. A later scan reuses the lists only when the inputs are equal and every recorded question gets
//! the same answer again, so the scan would have taken the same path to the
//! same result; any difference recomputes from source.
//!
//! The file name is a SHA-256 over the analyzer identity, the text and the
//! name inputs, so only the same build and inputs find an entry; the analyzer identity and the semantic payload
//! digest must also match, and the recorded questions must replay. Entries are written
//! once and never rewritten: a context change that no stored trace answers
//! recomputes and at most adds an entry, so an existing cache file never changes bytes
//! under a repair attempt's binding. Every failure (untrusted or unusable
//! base, unreadable, oversized, corrupt, other build) is a miss.

use super::{
    CacheLayer, cache_base_untrusted_reason, cache_dir_not_a_directory_reason, cache_layer_dir,
    encode_integrity_body_compact, semantic_body_digest,
};
use crate::analysis::syntax::MacroBindingSite;
use sha2::Digest;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// On-disk shape version. Bump when [`MacroSiteScanEnvelope`],
/// [`PersistedMacroSiteScan`] or the serialized [`MacroBindingSite`] changes
/// shape. Scan semantics are gated by the analyzer identity, which changes
/// with every build of different source.
/// `0.2`: an entry records its package questions, and its name no longer
/// binds the whole package list (#13738).
/// `0.3`: a site in a macro call records that call (#23459).
pub(crate) const MACRO_SITE_SCAN_CACHE_SCHEMA_VERSION: &str = "0.3";

const MACRO_SITE_SCAN_DIGEST_DOMAIN: &str = "ripr-cache:MacroSiteScanEnvelope:v1";

/// Largest entry this layer reads or writes. An entry holds one file's sites
/// and callback questions, normally well under a kilobyte; a file past this
/// is corrupt or planted and is neither read whole nor written.
const MAX_ENTRY_BYTES: u64 = 4 * 1024 * 1024;

/// One file's scan inputs, recorded callback questions and resulting sites.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PersistedMacroSiteScan {
    /// Byte length of the scanned text. The text itself and the name inputs
    /// (union names, per-name queries) are bound by the SHA-256 entry name,
    /// which only an equal input reproduces.
    pub(crate) source_len: usize,
    /// Every distinct "does this root name a workspace package" question and
    /// its answer. The package list itself is not bound: a list that answers
    /// these the same way gives the same scan.
    pub(crate) package_questions: Vec<(String, bool)>,
    /// Every distinct `module_resolved(line, declaration)` question and its
    /// answer.
    pub(crate) module_questions: Vec<(usize, String, bool)>,
    /// Every distinct `drop_in_verified(crate)` question and its answer.
    pub(crate) drop_in_questions: Vec<(String, bool)>,
    /// The admission union's sites.
    pub(crate) union: Vec<(String, MacroBindingSite)>,
    /// The per-name queries' sites.
    pub(crate) singletons: Vec<(String, MacroBindingSite)>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct MacroSiteScanEnvelope {
    #[serde(default, skip_serializing)]
    payload_digest: Option<String>,
    macro_site_scan_cache_schema_version: String,
    analyzer_version: String,
    scan: PersistedMacroSiteScan,
}

impl MacroSiteScanEnvelope {
    fn expected_digest(&self) -> Result<String, String> {
        semantic_body_digest(MACRO_SITE_SCAN_DIGEST_DOMAIN, self)
    }
}

/// The name an entry for `source` scanned with these name inputs is stored
/// under by this build: a SHA-256 over a length-framed encoding of the
/// analyzer identity and all of them. The identity is part of the name so a
/// rebuilt or upgraded ripr writes its own entry instead of finding the old
/// build's file in place, which it can neither read nor (write-once) replace.
pub(crate) fn macro_site_scan_key(
    source: &str,
    trusted: &[&str],
    singleton_names: &[&str],
) -> String {
    macro_site_scan_key_for(
        crate::build_identity::cache_identity(),
        source,
        trusted,
        singleton_names,
    )
}

fn macro_site_scan_key_for(
    analyzer_identity: &str,
    source: &str,
    trusted: &[&str],
    singleton_names: &[&str],
) -> String {
    let mut hasher = sha2::Sha256::new();
    let mut frame = |bytes: &[u8]| {
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    frame(MACRO_SITE_SCAN_DIGEST_DOMAIN.as_bytes());
    frame(analyzer_identity.as_bytes());
    frame(source.as_bytes());
    for list in [trusted, singleton_names] {
        frame(&(list.len() as u64).to_le_bytes());
        for item in list {
            frame(item.as_bytes());
        }
    }
    format!("{:x}", hasher.finalize())
}

/// Reads and writes `{cache_base}/repo-macro-site-scans/{schema}/{key}.json`.
pub(crate) struct RepoMacroSiteScanCache {
    dir: PathBuf,
    base: PathBuf,
    unusable_base_reason: OnceLock<Option<String>>,
}

impl RepoMacroSiteScanCache {
    pub(crate) fn at(workspace_root: &Path) -> Self {
        let dir = cache_layer_dir(workspace_root, CacheLayer::MacroSiteScans)
            .join(MACRO_SITE_SCAN_CACHE_SCHEMA_VERSION);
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
                .join(CacheLayer::MacroSiteScans.name())
                .join(MACRO_SITE_SCAN_CACHE_SCHEMA_VERSION),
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
    pub(crate) fn load(&self, key: &str) -> Option<PersistedMacroSiteScan> {
        if self.unusable_base_reason().is_some() {
            return None;
        }
        let bytes =
            crate::bounded_input::read_cache_file_with_limit(self.entry_path(key), MAX_ENTRY_BYTES)
                .ok()?;
        let envelope = serde_json::from_slice::<MacroSiteScanEnvelope>(&bytes).ok()?;
        if envelope.macro_site_scan_cache_schema_version != MACRO_SITE_SCAN_CACHE_SCHEMA_VERSION
            || envelope.analyzer_version != crate::build_identity::cache_identity()
        {
            return None;
        }
        let expected = envelope.expected_digest().ok()?;
        (envelope.payload_digest.as_deref() == Some(expected.as_str())).then_some(envelope.scan)
    }

    /// Writes `scan` under `key` unless an entry of that name already exists.
    /// Best effort: an error leaves the next run to scan from source.
    pub(crate) fn store_new(&self, key: &str, scan: &PersistedMacroSiteScan) -> Result<(), String> {
        if let Some(reason) = self.unusable_base_reason() {
            return Err(reason.to_owned());
        }
        let path = self.entry_path(key);
        // A read-only caller (#13945) creates no directory; an existing entry
        // is never rewritten.
        if crate::atomic_file::cache_mutation_suppressed(&path) || path.exists() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir)
            .map_err(|err| format!("create macro site scan cache dir failed: {err}"))?;
        let envelope = MacroSiteScanEnvelope {
            payload_digest: None,
            macro_site_scan_cache_schema_version: MACRO_SITE_SCAN_CACHE_SCHEMA_VERSION.to_owned(),
            analyzer_version: crate::build_identity::cache_identity().to_owned(),
            scan: scan.clone(),
        };
        let bytes = encode_integrity_body_compact(&envelope, envelope.expected_digest()?)?;
        if bytes.len() as u64 > MAX_ENTRY_BYTES {
            return Err("macro site scan entry exceeds its size ceiling".to_owned());
        }
        crate::atomic_file::write_cache(&path, &bytes, "macro site scan cache")
    }
}

#[cfg(test)]
mod tests;

//! Private commitments to raw Rust bytes actually loaded by one analysis.
//!
//! These are per-path observations, not a complete dependency identity. Cached
//! syntax text, decoded geometry and a later filesystem read cannot mint them.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
enum Commitment {
    Captured(String),
    Unavailable,
    Conflicting,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ConsumedRustSources {
    paths: BTreeMap<PathBuf, Commitment>,
    /// Populated when the Rust index builder ran with a file-fact cache;
    /// `None` when no cache stats were produced for this carrier.
    pub(crate) file_fact_cache: Option<crate::analysis::seam_cache::FileFactCacheStats>,
}

impl ConsumedRustSources {
    /// True when this carrier recorded no Rust source observations (for example
    /// the diff-scoped no-impact fast path, which reads no Rust content).
    pub(crate) fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// Observe the raw loaded buffer before parsing or consulting fact caches.
    pub(crate) fn record(&mut self, path: &Path, bytes: Option<&[u8]>) {
        // An empty, absolute or escaping key cannot be vouched for under the
        // snapshot root. It is kept as a conflicting observation so it forces
        // a refusal instead of being silently dropped.
        let observed = if is_normal_relative_path(path) {
            bytes.map_or(Commitment::Unavailable, |bytes| {
                Commitment::Captured(format!("{:x}", Sha256::digest(bytes)))
            })
        } else {
            Commitment::Conflicting
        };
        self.paths
            .entry(path.to_path_buf())
            .and_modify(|previous| {
                if *previous != observed {
                    *previous = Commitment::Conflicting;
                }
            })
            .or_insert(observed);
    }

    /// Fold another carrier's observations in, path by path, with the same
    /// conflict rule as [`Self::record`].
    pub(crate) fn absorb(&mut self, other: ConsumedRustSources) {
        for (path, observed) in other.paths {
            self.paths
                .entry(path)
                .and_modify(|previous| {
                    if *previous != observed {
                        *previous = Commitment::Conflicting;
                    }
                })
                .or_insert(observed);
        }
    }

    /// Whether this producer attempted to capture the path, including failed
    /// or conflicting reads. Distinguishes an unavailable capture from a file
    /// outside this analysis when binding optional semantic enrichment.
    pub(crate) fn was_observed(&self, relative: &Path) -> bool {
        self.paths.contains_key(relative)
    }

    /// Resolve an observed relative key. The consumer owns admission under the
    /// snapshot root; this carrier never reads or canonicalizes the filesystem.
    pub(crate) fn digest(&self, relative: &Path) -> Option<String> {
        if !is_normal_relative_path(relative) {
            return None;
        }
        match self.paths.get(relative)? {
            Commitment::Captured(digest) => Some(digest.clone()),
            Commitment::Unavailable | Commitment::Conflicting => None,
        }
    }

    /// Whether any captured commitment lies strictly below the relative
    /// directory `dir` (#14099: a deleted directory took its files with it).
    /// Component-wise, so `src/nest` does not cover `src/nested/a.rs`.
    pub(crate) fn any_captured_below(&self, dir: &Path) -> bool {
        is_normal_relative_path(dir)
            && self.paths.iter().any(|(path, observed)| {
                matches!(observed, Commitment::Captured(_)) && path != dir && path.starts_with(dir)
            })
    }

    /// Re-verify, at request time, that the bytes behind `paths` still match
    /// what this carrier captured while the producer ran (#7357 card
    /// currentness). `read` returns the path's current raw bytes, or `None`
    /// when they cannot be read. Only paths with a captured commitment are
    /// checked: an uncommitted path (non-Rust, outside the inventory corpus)
    /// makes no claim and cannot drift. A captured path that is now unreadable
    /// or hashes differently is `Drifted`. Nothing is rescanned or minted: the
    /// caller names the paths, this owner decides.
    pub(crate) fn first_drift<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a Path>,
        mut read: impl FnMut(&Path) -> Option<Vec<u8>>,
    ) -> Option<CustodyRefusal> {
        for path in paths {
            let Some(expected) = self.digest(path) else {
                continue;
            };
            let unchanged =
                read(path).is_some_and(|bytes| format!("{:x}", Sha256::digest(&bytes)) == expected);
            if !unchanged {
                return Some(CustodyRefusal::Drifted(path.to_path_buf()));
            }
        }
        None
    }

    /// Establish that two producers consumed the same Rust bytes (#7357).
    ///
    /// `findings` is the carrier the findings producer observed while it loaded
    /// the Rust sources it analyzed; `inventory` is the carrier the seam
    /// inventory observed over the whole analyzable Rust corpus before its own
    /// parse and cache access. Agreement requires every path the findings
    /// producer consumed to be captured by both with the same digest, and
    /// every inventory observation to be a captured one. A path only the
    /// inventory observed cannot contradict the findings, but it is part of
    /// the returned commitment, because the inventory (and so every card) read
    /// it. Neither carrier is rescanned: this compares what each producer
    /// recorded while its own bytes were live.
    ///
    /// This is a conservative per-path context commitment, not a portable
    /// dependency identity: it is silent about non-Rust inputs and about
    /// anything outside the inventory corpus.
    pub(crate) fn establish_agreement(
        findings: &Self,
        inventory: &Self,
    ) -> Result<ContextCommitment, CustodyRefusal> {
        if findings.paths.is_empty() {
            return Err(CustodyRefusal::FindingsObservedNothing);
        }
        for (path, observed) in &findings.paths {
            let Commitment::Captured(findings_digest) = observed else {
                return Err(CustodyRefusal::FindingsUnobserved(path.clone()));
            };
            match inventory.paths.get(path) {
                Some(Commitment::Captured(inventory_digest))
                    if inventory_digest == findings_digest => {}
                Some(Commitment::Captured(_)) => {
                    return Err(CustodyRefusal::Moved(path.clone()));
                }
                Some(Commitment::Unavailable | Commitment::Conflicting) | None => {
                    return Err(CustodyRefusal::InventoryUnobserved(path.clone()));
                }
            }
        }
        let mut hasher = Sha256::new();
        hasher.update(b"ripr-consumed-rust-context-v1");
        for (path, observed) in &inventory.paths {
            let Commitment::Captured(digest) = observed else {
                return Err(CustodyRefusal::InventoryUnobserved(path.clone()));
            };
            hasher.update([0]);
            hasher.update(path.as_os_str().as_encoded_bytes());
            hasher.update([0]);
            hasher.update(digest.as_bytes());
        }
        Ok(ContextCommitment(format!(
            "rust-context:sha256:{:x}",
            hasher.finalize()
        )))
    }
}

/// A conservative commitment to the Rust context two producers agreed on. It
/// is only minted by [`ConsumedRustSources::establish_agreement`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ContextCommitment(String);

impl ContextCommitment {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why agreement between the findings and inventory carriers could not be
/// established. Every variant withholds the claims that need custody.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CustodyRefusal {
    /// The findings producer recorded no Rust source at all.
    FindingsObservedNothing,
    /// The findings producer's own observation of this path is unavailable or
    /// conflicting.
    FindingsUnobserved(PathBuf),
    /// The inventory has no captured observation of a path the findings
    /// consumed (absent from its corpus, unavailable, conflicting, or an
    /// out-of-root key), or holds an uncaptured observation of its own.
    InventoryUnobserved(PathBuf),
    /// The two producers read different bytes for this path: the saved source
    /// moved between them.
    Moved(PathBuf),
    /// A request-time re-read found this path's bytes differ from (or are
    /// missing against) what the snapshot's producer captured.
    Drifted(PathBuf),
}

impl CustodyRefusal {
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::FindingsObservedNothing => {
                "the findings producer recorded no consumed Rust source bytes".to_string()
            }
            Self::FindingsUnobserved(path) => format!(
                "the findings producer has no captured observation of `{}`",
                shown(path)
            ),
            Self::InventoryUnobserved(path) => format!(
                "the seam inventory has no captured observation of `{}`",
                shown(path)
            ),
            Self::Moved(path) => format!(
                "`{}` changed between the findings pass and the seam inventory pass",
                shown(path)
            ),
            Self::Drifted(path) => format!(
                "`{}` changed on disk after the snapshot captured it",
                path.display()
            ),
        }
    }
}

/// Repo-relative paths read with `/` separators in every user-facing reason,
/// on Windows too, matching how the rest of the output names files.
fn shown(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn is_normal_relative_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

#[cfg(test)]
mod tests;

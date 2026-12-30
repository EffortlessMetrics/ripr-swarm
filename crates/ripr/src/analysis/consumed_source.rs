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
    /// Files read only for the `cfg` gates they may hold (#15037). A change to
    /// one can change a finding, so drift and agreement cover them, but no
    /// index holds them: they are not analyzed sources, and [`Self::digest`]
    /// never answers for them.
    gate_paths: BTreeMap<PathBuf, Commitment>,
    /// Raw bytes the Python and TypeScript adapters read (#20432). Kept apart
    /// from [`Self::paths`]: Rust agreement, the context commitment and the
    /// LSP never consult them. A reader takes them with
    /// [`Self::take_preview_sources`].
    preview_paths: BTreeMap<PathBuf, Commitment>,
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
        observe(&mut self.paths, path.to_path_buf(), commit(path, bytes));
    }

    /// Observe the raw bytes of a file read only for the gates it may hold.
    pub(crate) fn record_gate_read(&mut self, path: &Path, bytes: Option<&[u8]>) {
        observe(
            &mut self.gate_paths,
            path.to_path_buf(),
            commit(path, bytes),
        );
    }

    /// Observe the raw bytes a preview (Python or TypeScript) adapter read.
    #[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
    pub(crate) fn record_preview(&mut self, path: &Path, bytes: &[u8]) {
        observe(
            &mut self.preview_paths,
            path.to_path_buf(),
            commit(path, Some(bytes)),
        );
    }

    /// Move the preview observations out as a carrier of their own, so the
    /// request-time drift check ([`Self::first_drift`]) covers them.
    pub(crate) fn take_preview_sources(&mut self) -> ConsumedRustSources {
        ConsumedRustSources {
            paths: std::mem::take(&mut self.preview_paths),
            ..ConsumedRustSources::default()
        }
    }

    /// Keep only the captured paths whose `read` bytes still hash to what was
    /// captured.
    pub(crate) fn retain_matching(&mut self, mut read: impl FnMut(&Path) -> Option<Vec<u8>>) {
        self.paths.retain(|path, observed| {
            let Commitment::Captured(digest) = observed else {
                return false;
            };
            read(path).is_some_and(|bytes| format!("{:x}", Sha256::digest(&bytes)) == *digest)
        });
    }

    /// Fold another carrier's observations in, path by path, with the same
    /// conflict rule as [`Self::record`].
    pub(crate) fn absorb(&mut self, other: ConsumedRustSources) {
        for (path, observed) in other.paths {
            observe(&mut self.paths, path, observed);
        }
        for (path, observed) in other.gate_paths {
            observe(&mut self.gate_paths, path, observed);
        }
        for (path, observed) in other.preview_paths {
            observe(&mut self.preview_paths, path, observed);
        }
    }

    /// Whether this producer attempted to capture the path as an analyzed
    /// source, including failed or conflicting reads; a gate-only read does not
    /// count. Distinguishes an unavailable capture from a file outside this
    /// analysis when binding optional semantic enrichment.
    pub(crate) fn was_observed(&self, relative: &Path) -> bool {
        self.paths.contains_key(relative)
    }

    /// Every path this producer attempted to capture as an analyzed source.
    pub(crate) fn observed_paths(&self) -> impl Iterator<Item = &Path> {
        self.paths.keys().map(PathBuf::as_path)
    }

    /// Resolve an observed relative key of an analyzed source. The consumer
    /// owns admission under the snapshot root; this carrier never reads or
    /// canonicalizes the filesystem.
    pub(crate) fn digest(&self, relative: &Path) -> Option<String> {
        captured_digest(&self.paths, relative).map(str::to_string)
    }

    /// Whether the findings rest on captured bytes of `relative`: an analyzed
    /// source, or a file read only for its gates.
    pub(crate) fn is_captured_input(&self, relative: &Path) -> bool {
        self.captured_digests(relative).next().is_some()
    }

    fn captured_digests<'a>(&'a self, relative: &'a Path) -> impl Iterator<Item = &'a str> {
        [&self.paths, &self.gate_paths]
            .into_iter()
            .filter_map(move |paths| captured_digest(paths, relative))
    }

    /// Whether any captured commitment lies strictly below the relative
    /// directory `dir` (#14099: a deleted directory took its files with it).
    /// Component-wise, so `src/nest` does not cover `src/nested/a.rs`.
    pub(crate) fn any_captured_below(&self, dir: &Path) -> bool {
        is_normal_relative_path(dir)
            && self
                .paths
                .iter()
                .chain(&self.gate_paths)
                .any(|(path, observed)| {
                    matches!(observed, Commitment::Captured(_))
                        && path != dir
                        && path.starts_with(dir)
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
            let expected: Vec<&str> = self.captured_digests(path).collect();
            if expected.is_empty() {
                continue;
            }
            let unchanged = read(path).is_some_and(|bytes| {
                let current = format!("{:x}", Sha256::digest(&bytes));
                expected.iter().all(|digest| *digest == current)
            });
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
        for (path, observed) in findings.paths.iter().chain(&findings.gate_paths) {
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

fn commit(path: &Path, bytes: Option<&[u8]>) -> Commitment {
    // An empty, absolute or escaping key cannot be vouched for under the
    // snapshot root. It is kept as a conflicting observation so it forces
    // a refusal instead of being silently dropped.
    if !is_normal_relative_path(path) {
        return Commitment::Conflicting;
    }
    bytes.map_or(Commitment::Unavailable, |bytes| {
        Commitment::Captured(format!("{:x}", Sha256::digest(bytes)))
    })
}

/// Keep one observation of `path`: two that differ conflict.
fn observe(paths: &mut BTreeMap<PathBuf, Commitment>, path: PathBuf, observed: Commitment) {
    paths
        .entry(path)
        .and_modify(|previous| {
            if *previous != observed {
                *previous = Commitment::Conflicting;
            }
        })
        .or_insert(observed);
}

fn captured_digest<'a>(
    paths: &'a BTreeMap<PathBuf, Commitment>,
    relative: &Path,
) -> Option<&'a str> {
    if !is_normal_relative_path(relative) {
        return None;
    }
    match paths.get(relative)? {
        Commitment::Captured(digest) => Some(digest),
        Commitment::Unavailable | Commitment::Conflicting => None,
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

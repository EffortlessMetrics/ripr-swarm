//! Analyzable Rust corpus for repo seam inventory.
//!
//! `ripr check` already drops generated Rust through
//! [`GeneratedRustSources`]. Seam inventory used to walk the
//! raw `discover_rust_files` set, so the same files became seams in
//! repo-exposure. This module is the single owner for the analyzable file
//! set, the skipped generated paths, and the fingerprint of that same set.

use super::language::{GeneratedRustSources, LanguageId, route};
use super::seam_cache::corpus_fingerprint;
use super::workspace;
use crate::config::RiprConfig;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Apply diff-aware generated-source policy before observing absent Rust input.
/// All changed paths are required: an absent changed checksum marker still
/// excludes its vendored crate, just as in the Rust diff adapter.
pub(crate) fn absent_changed_rust_file_limitations(
    root: &Path,
    config: &RiprConfig,
    changed_paths: &[PathBuf],
) -> Result<Vec<crate::analysis_outcome::AnalysisLimitation>, String> {
    let generated = GeneratedRustSources::for_changed_paths(
        root,
        &config.languages().rust,
        changed_paths.iter().map(PathBuf::as_path),
    );
    let absent = workspace::changed_source_files_absent_from_worktree(
        root,
        changed_paths
            .iter()
            .map(PathBuf::as_path)
            .filter(|path| route(path) == Some(LanguageId::Rust) && !generated.contains(path)),
    );
    workspace::supplement_absent_file_limitations(root, &absent)
}

/// Discovered Rust files after the generated-source predicate `ripr check`
/// uses, plus the skipped paths and the fingerprint of the analyzable set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AnalyzableRustCorpus {
    pub(crate) analyzable: Vec<PathBuf>,
    pub(crate) skipped_generated: Vec<PathBuf>,
    pub(crate) naming_only_skips: Vec<PathBuf>,
    pub(crate) fingerprint: Option<String>,
    /// Directories and files the tolerant walk could not read and left out of
    /// every field above. Empty for the strict walk, which refuses instead.
    pub(crate) unreadable_paths: Vec<PathBuf>,
}

/// Size of admitted workspace and owner-attribution inputs. File sizes use
/// metadata; the shared generated-source classifier may read bounded headers
/// and vendor markers, but this census never loads or indexes the corpus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CorpusPayloadSize {
    pub(crate) file_count: usize,
    pub(crate) total_bytes: u64,
}

/// Classification retained in the review-comments receipt when admission fails.
#[derive(Debug)]
pub(crate) struct CorpusPayloadError {
    pub(crate) category: &'static str,
    pub(crate) detail: String,
}

impl From<String> for CorpusPayloadError {
    fn from(detail: String) -> Self {
        Self {
            category: "analysis_failed",
            detail,
        }
    }
}

impl From<CorpusPayloadError> for String {
    fn from(error: CorpusPayloadError) -> Self {
        error.detail
    }
}

/// Use the inventory's discovery/generated-file predicate, without computing
/// its cache fingerprint. Add changed owner inputs because attribution also
/// reads files outside that canonical corpus. Count each present path once;
/// absent changed paths remain available for the downstream absence warning.
pub(crate) fn analyzable_corpus_payload_size(
    root: &Path,
    config: &RiprConfig,
    owner_files: &[PathBuf],
) -> Result<CorpusPayloadSize, CorpusPayloadError> {
    let _scope = super::syntax::run_memo::enter();
    let (discovered, unreadable) = workspace::discover_rust_files_tolerating_unreadable(root)?;
    if !unreadable.is_empty() {
        let owners = owner_files.iter().cloned().collect();
        workspace::refuse_unreadable_dir_over_changed_path(&unreadable, &owners)?;
        let paths = unreadable
            .into_iter()
            .map(|(path, _)| path)
            .collect::<Vec<_>>();
        if let Some(reason) = workspace::unreadable_paths_partial_reason(&paths) {
            return Err(CorpusPayloadError {
                category: crate::analysis_outcome::AnalysisLimitationKind::LanguageScopeUnsupported
                    .as_str(),
                detail: format!("review-comments evidence is incomplete: {reason}"),
            });
        }
    }
    let generated_sources = GeneratedRustSources::for_repo(root, &config.languages().rust);
    let mut analyzable = Vec::new();
    for path in discovered {
        super::cancellation::checkpoint()?;
        if !generated_sources.contains(&path) {
            analyzable.push(path);
        }
    }
    corpus_payload_size_for_paths(root, analyzable, owner_files).map_err(Into::into)
}

fn corpus_payload_size_for_paths(
    root: &Path,
    analyzable: Vec<PathBuf>,
    owner_files: &[PathBuf],
) -> Result<CorpusPayloadSize, String> {
    let mut files = analyzable
        .into_iter()
        .map(|path| (path, true))
        .collect::<BTreeMap<_, _>>();
    for path in owner_files {
        files.entry(path.clone()).or_insert(false);
    }
    let mut total_bytes = 0u64;
    let mut file_count = 0usize;
    for (path, discovered) in &files {
        super::cancellation::checkpoint()?;
        let full = root.join(path);
        let size = match crate::analysis::committed_source::committed_bytes_at(&full) {
            Some(bytes) => bytes.map(|bytes| bytes.len() as u64),
            None => std::fs::metadata(&full).map(|metadata| metadata.len()),
        };
        let size = match size {
            Ok(size) => size,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound && !discovered => {
                continue;
            }
            Err(err) => {
                return Err(format!(
                    "stat {} failed: {err}; check the path exists and is readable",
                    path.display()
                ));
            }
        };
        file_count += 1;
        total_bytes = total_bytes.saturating_add(size);
    }
    Ok(CorpusPayloadSize {
        file_count,
        total_bytes,
    })
}

/// Walk `root` and keep the generated-Rust files `ripr check` skips out of
/// the inventory corpus. The fingerprint covers only analyzable files so a
/// generated-file edit does not bust the seam cache.
pub(crate) fn discover_analyzable_rust_corpus(
    root: &Path,
    config: &RiprConfig,
) -> Result<AnalyzableRustCorpus, String> {
    let discovered = workspace::discover_rust_files(root)?;
    Ok(partition_analyzable_rust_corpus(root, discovered, config))
}

/// [`discover_analyzable_rust_corpus`] that skips an unreadable below-root
/// directory or file and records it in `unreadable_paths` so the caller
/// discloses the gap; an unreadable root is still an error.
pub(crate) fn discover_analyzable_rust_corpus_tolerating_unreadable(
    root: &Path,
    config: &RiprConfig,
) -> Result<AnalyzableRustCorpus, String> {
    let (discovered, unreadable_paths) =
        workspace::discover_readable_rust_files(root, &BTreeSet::new())?;
    let mut corpus = partition_analyzable_rust_corpus(root, discovered, config);
    corpus.unreadable_paths = unreadable_paths;
    Ok(corpus)
}

pub(crate) fn partition_analyzable_rust_corpus(
    root: &Path,
    discovered: Vec<PathBuf>,
    config: &RiprConfig,
) -> AnalyzableRustCorpus {
    let generated_sources = GeneratedRustSources::for_repo(root, &config.languages().rust);
    partition_with_generated_sources(root, discovered, generated_sources, None).0
}

/// Pilot selects the same diff-bound exclusions for source, evidence and absence.
/// The boolean observes membership differences from ordinary repo exposure;
/// disclosure and this observation are fresh even when selected bytes hit cache.
pub(crate) fn discover_analyzable_rust_corpus_for_changed_paths(
    root: &Path,
    config: &RiprConfig,
    changed_paths: &[PathBuf],
) -> Result<(AnalyzableRustCorpus, bool), String> {
    let discovered = workspace::discover_rust_files(root)?;
    Ok(partition_changed_path_corpus(
        root,
        config,
        changed_paths,
        discovered,
    ))
}

/// Tolerant form of [`discover_analyzable_rust_corpus_for_changed_paths`]: an
/// unreadable unchanged path is skipped and recorded, while a changed path is
/// never dropped (an unreadable changed file keeps failing the run).
pub(crate) fn discover_analyzable_rust_corpus_for_changed_paths_tolerating_unreadable(
    root: &Path,
    config: &RiprConfig,
    changed_paths: &[PathBuf],
) -> Result<(AnalyzableRustCorpus, bool), String> {
    let keep = changed_paths.iter().cloned().collect::<BTreeSet<_>>();
    let (discovered, unreadable_paths) = workspace::discover_readable_rust_files(root, &keep)?;
    let (mut corpus, diff_bound) =
        partition_changed_path_corpus(root, config, changed_paths, discovered);
    corpus.unreadable_paths = unreadable_paths;
    Ok((corpus, diff_bound))
}

fn partition_changed_path_corpus(
    root: &Path,
    config: &RiprConfig,
    changed_paths: &[PathBuf],
    discovered: Vec<PathBuf>,
) -> (AnalyzableRustCorpus, bool) {
    let generated = GeneratedRustSources::for_changed_paths(
        root,
        &config.languages().rust,
        changed_paths.iter().map(PathBuf::as_path),
    );
    let canonical = GeneratedRustSources::for_repo(root, &config.languages().rust);
    partition_with_generated_sources(root, discovered, generated, Some(canonical))
}

fn partition_with_generated_sources(
    root: &Path,
    discovered: Vec<PathBuf>,
    generated_sources: GeneratedRustSources<'_>,
    canonical: Option<GeneratedRustSources<'_>>,
) -> (AnalyzableRustCorpus, bool) {
    let _scope = super::syntax::run_memo::enter();
    let mut analyzable = Vec::new();
    let mut skipped_generated = Vec::new();
    let mut naming_only_skips = Vec::new();
    let mut diff_bound = false;
    for path in discovered {
        if generated_sources.contains(&path) {
            diff_bound |= canonical.as_ref().is_some_and(|view| !view.contains(&path));
            if generated_sources.is_convention_only_exclusion(&path) {
                naming_only_skips.push(path.clone());
            }
            skipped_generated.push(path);
        } else {
            analyzable.push(path);
        }
    }
    let fingerprint = corpus_fingerprint(root, &analyzable);
    (
        AnalyzableRustCorpus {
            analyzable,
            skipped_generated,
            naming_only_skips,
            fingerprint,
            unreadable_paths: Vec::new(),
        },
        diff_bound,
    )
}

/// Producer-owned, character-bounded recovery shared by diff and repo output.
/// Only naming-only exclusions receive the handwritten opt-in action.
pub(crate) fn generated_rust_recovery(skipped: &[PathBuf], naming_only: &[PathBuf]) -> String {
    let (paths, naming) = if naming_only.is_empty() {
        (skipped, false)
    } else {
        (naming_only, true)
    };
    let mut listed = paths
        .iter()
        .take(3)
        .map(|path| {
            crate::terminal_text::prose_path_text(&path.to_string_lossy().replace('\\', "/"))
        })
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() > 3 {
        listed.push_str(&format!(" and {} more", paths.len() - 3));
    }
    if listed.chars().count() > 160 {
        listed = format!("{}…", listed.chars().take(159).collect::<String>());
    }
    if naming {
        format!(
            "Files skipped only by naming conventions: {listed}. If these are hand-written, declare exact repository-relative paths in `[languages.rust] handwritten_files`. Explicit generated_file_patterns, generator headers and vendor markers remain excluded."
        )
    } else {
        format!(
            "Generated or vendored files excluded: {listed}. These match explicit generated_file_patterns, generator headers or vendor markers. handwritten_files cannot override those signals; correct only an inaccurate exclusion or analyze the original hand-written source."
        )
    }
}

#[cfg(test)]
mod tests;
